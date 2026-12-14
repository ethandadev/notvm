import AppKit

// 33.5 - 36.0: "Written from scratch.", a word on each eighth. "In Rust." "Free." "Open source."

enum Made {
  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    if ft < At.rust {
      c.background = .black
      scratch(c, t)
    } else if ft < At.free {
      c.background = .white
      c.word(T("In Rust.", 360), at: mid, Pal.ink, scale: pop(t, At.rust, from: 1.24), alpha: appear(t, At.rust, 0.03))
    } else if ft < At.openSource {
      c.background = .black
      let s = T("Free.", 420)
      c.word(s, at: mid, .brand(s), scale: pop(t, At.free, from: 1.26), alpha: appear(t, At.free, 0.03))
    } else {
      c.background = .white
      c.word(T("Open source.", 272), at: mid, Pal.ink, scale: pop(t, At.openSource, from: 1.2), alpha: appear(t, At.openSource, 0.03))
    }
  }

  /// Solid type, each word snapping into its place in the finished line.
  static func scratch(_ c: Canvas, _ t: Double) {
    let phrase = "Written from scratch."
    let spec = Type.spec(182)
    let whole = Type.sprite(phrase, spec)
    let glyphs = Type.letters(phrase, spec)
    let o = c.spriteOrigin(whole, mid, .center)
    var at = 0
    for (i, word) in phrase.split(separator: " ").enumerated() {
      let letters = glyphs[at..<(at + word.count)]
      at += word.count
      let t0 = At.words[i]
      if t < t0 - 1e-6 { continue }
      let box = letters.reduce(CGRect.null) { $0.union($1.ink) }
      c.group {
        c.scale(pop(t, t0, from: 1.1, f: 6, z: 0.7), about: CGPoint(x: o.x + box.midX, y: o.y - whole.capHeight / 2))
        for g in letters { c.mask(g.tex, g.rect.offsetBy(dx: o.x, dy: o.y), .solid(.white), local: g.rect) }
      }
    }
  }
}
