import AppKit

// 25.0 - 31.0: the README's table, four numbers of it, against Apple's Virtualization framework
// running the same Linux on an M3 Max: including the row where notvm is slower, on purpose.

enum Speed {
  struct Stat {
    let at: Double
    let ours: Double, theirs: Double
    let text: (Double) -> String
    let label: String
  }

  static func grouped(_ v: Double) -> String {
    let n = Int(v.rounded())
    return n >= 1000 ? "\(n / 1000),\(String(format: "%03d", n % 1000))" : "\(n)"
  }

  static let stats: [Stat] = [
    Stat(at: At.reads, ours: 118_000, theirs: 23_000, text: { grouped($0) }, label: "4 KiB disk reads a second, one at a time"),
    Stat(at: At.disk, ours: 8.2, theirs: 6.0, text: { String(format: "%.1f GB/s", $0) }, label: "reading a gigabyte from disk"),
    Stat(at: At.boot, ours: 6.9, theirs: 7.0, text: { String(format: "%.1f s", $0) }, label: "from start to a login prompt"),
    Stat(at: At.writes, ours: 1_700, theirs: 6_700, text: { grouped($0) }, label: "flushed 4 KiB writes a second"),
  ]

  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = .black
    if ft < At.slower { number(c, t, ft) } else if ft < At.safe { slower(c, t) } else { safe(c, t) }
  }

  static func number(_ c: Canvas, _ t: Double, _ ft: Double) {
    let s = stats.last { $0.at <= ft + 1e-9 } ?? stats[0]
    let grow = E.expoOut(prog(t, s.at, 0.5))
    let counted = E.expoOut(prog(ft, s.at - 0.03, 0.45))
    let big = T(s.text(s.ours * counted), 320, digits: true)
    c.word(big, at: CGPoint(x: 960, y: 322), .brand(big), scale: pop(t, s.at, from: 1.12) * drift(t, s.at, 0.02), alpha: appear(t, s.at, 0.03))
    c.word(T(s.label, 58, .semibold), at: CGPoint(x: 960, y: 560 + rise(t, s.at, 30)), .white, alpha: appear(t, s.at + 0.03, 0.1))

    let most = max(s.ours, s.theirs)
    let rows: [(String, Double, Bool)] = [("notvm", s.ours, true), ("Apple’s framework", s.theirs, false)]
    for (i, row) in rows.enumerated() {
      let y = 718 + CGFloat(i) * 100
      let a = appear(t, s.at + 0.04 + 0.04 * Double(i), 0.1)
      c.word(T(row.0, 36, .semibold), at: CGPoint(x: 508, y: y), row.2 ? .white : Pal.mutedOnDark, alpha: a, align: .right)
      let full = CGFloat(890 * row.1 / most)
      let w = max(46, full * CGFloat(grow))
      let bar = CGRect(x: 548, y: y - 23, width: w, height: 46)
      c.group {
        c.alpha(a)
        c.rect(bar, radius: 23, row.2 ? .linear(CGPoint(x: 548, y: y), CGPoint(x: 548 + full, y: y), Pal.brand) : .solid(.hex(0x47474d)))
        c.word(T(s.text(row.1), 36, .semibold, digits: true), at: CGPoint(x: bar.maxX + 24, y: y), row.2 ? .white : Pal.mutedOnDark, align: .left)
      }
    }
    if s.at == At.boot {
      c.word(T("Shorter is better.", 28, .semibold), at: CGPoint(x: 960, y: 934), Pal.mutedOnDark, alpha: appear(t, s.at + 0.1, 0.1))
    }
    footnote(c, 1)
  }

  static func footnote(_ c: Canvas, _ a: Double) {
    c.word(T("Compared with Apple’s Virtualization framework running the same Linux on an M3 Max, 4 cores, 4 GiB. Median of three runs.", 24, .semibold),
           at: CGPoint(x: 960, y: 1040), Pal.mutedOnDark, alpha: a)
  }

  static func slower(_ c: Canvas, _ t: Double) {
    if t < At.purpose {
      c.word(T("Slower.", 330), at: CGPoint(x: 960, y: 540), .white, scale: pop(t, At.slower, from: 1.28) * drift(t, At.slower, 0.04), alpha: appear(t, At.slower, 0.03))
    } else {
      let s = T("On purpose.", 260)
      c.word(s, at: CGPoint(x: 960, y: 540), .brand(s), scale: pop(t, At.purpose, from: 1.24) * drift(t, At.purpose, 0.03), alpha: appear(t, At.purpose, 0.03))
    }
    footnote(c, 1)
  }

  static func safe(_ c: Canvas, _ t: Double) {
    c.reveal("So your files survive", Type.spec(150), at: CGPoint(x: 960, y: 420), t, from: At.safe - 0.08, stagger: 0.07, .solid(.white))
    let b = T("if the Mac crashes.", 150)
    c.reveal("if the Mac crashes.", Type.spec(150), at: CGPoint(x: 960, y: 600), t, from: At.safe + 0.18, stagger: 0.07, .brand(b))
    c.word(T("notvm puts a write barrier after each flushed write.", 40, .semibold), at: CGPoint(x: 960, y: 820 + rise(t, At.safe + 0.45, 30)),
           Pal.mutedOnDark, alpha: appear(t, At.safe + 0.45, 0.15))
  }
}
