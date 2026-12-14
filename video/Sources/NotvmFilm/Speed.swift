import AppKit

// 28.0 - 33.5: one number from the README's table at a time, with Apple's Virtualization
// framework (the same Linux, the same M3 Max) as one small line under it: and the row where
// notvm is slower, on purpose.

enum Speed {
  struct Stat {
    let at: Double
    let ours: Double
    let text: (Double) -> String
    let label: String
    let theirs: String
  }

  static func grouped(_ v: Double) -> String {
    let n = Int(v.rounded())
    return n >= 1000 ? "\(n / 1000),\(String(format: "%03d", n % 1000))" : "\(n)"
  }

  static let stats: [Stat] = [
    Stat(at: At.reads, ours: 118_000, text: { grouped($0) }, label: "4 KiB disk reads a second, one at a time",
         theirs: "Apple’s framework: 23,000"),
    Stat(at: At.disk, ours: 8.2, text: { String(format: "%.1f GB/s", $0) }, label: "reading a gigabyte from disk",
         theirs: "Apple’s framework: 6.0 GB/s"),
    Stat(at: At.writes, ours: 1_700, text: { grouped($0) }, label: "flushed 4 KiB writes a second",
         theirs: "Apple’s framework: 6,700"),
  ]

  static let grey = RGBA.hex(0xc7c7cc)

  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = .black
    if ft < At.slower { number(c, t, ft) } else if ft < At.safe { slower(c, t) } else { safe(c, t) }
  }

  static func number(_ c: Canvas, _ t: Double, _ ft: Double) {
    let s = stats.last { $0.at <= ft + 1e-9 } ?? stats[0]
    // the count is over in under a fifth of a second, so no frame holds a number that means nothing
    let counted = E.expoOut(prog(ft, s.at - 0.02, 0.18))
    let big = T(s.text(s.ours * counted), 400, digits: true)
    c.word(big, at: CGPoint(x: 960, y: 404), .brand(big), scale: pop(t, s.at, from: 1.14, f: 5), alpha: appear(t, s.at, 0.03))
    c.word(T(s.label, 76, .semibold), at: CGPoint(x: 960, y: 700 + rise(t, s.at, 30)), .white, alpha: appear(t, s.at + 0.02, 0.08))
    c.word(T(s.theirs, 52, .semibold), at: CGPoint(x: 960, y: 830 + rise(t, s.at + 0.05, 30)), grey, alpha: appear(t, s.at + 0.06, 0.1))
    footnote(c, 1)
  }

  static func footnote(_ c: Canvas, _ a: Double) {
    c.word(T("Same Linux on an M3 Max, 4 cores, 4 GiB, against Apple’s Virtualization framework. Median of three.", 31, .semibold),
           at: CGPoint(x: 960, y: 1020), grey, alpha: a)
  }

  static func slower(_ c: Canvas, _ t: Double) {
    if t < At.purpose {
      c.word(T("Slower.", 360), at: mid, .white, scale: pop(t, At.slower, from: 1.28), alpha: appear(t, At.slower, 0.03))
    } else {
      let s = T("On purpose.", 290)
      c.word(s, at: mid, .brand(s), scale: pop(t, At.purpose, from: 1.24), alpha: appear(t, At.purpose, 0.03))
    }
    footnote(c, 1)
  }

  static func safe(_ c: Canvas, _ t: Double) {
    c.reveal("So your files survive", Type.spec(166), at: CGPoint(x: 960, y: 390), t, from: At.safe - 0.08, stagger: 0.06, .solid(.white))
    let b = T("if the Mac crashes.", 166)
    c.reveal("if the Mac crashes.", Type.spec(166), at: CGPoint(x: 960, y: 590), t, from: At.safe + 0.14, stagger: 0.06, .brand(b))
    c.word(T("notvm puts a write barrier after each flushed write.", 54, .semibold), at: CGPoint(x: 960, y: 830 + rise(t, At.safe + 0.4, 30)),
           grey, alpha: appear(t, At.safe + 0.4, 0.12))
  }
}
