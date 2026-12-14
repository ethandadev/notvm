import AppKit

// 11.0 - 14.0: the one command that asks a Linux whether it is in a virtual machine, and its
// answer. The README's claim: systemd-detect-virt says none in a text-mode Linux.

enum Detect {
  static let command = "$ systemd-detect-virt"

  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = .black
    let spec = Type.spec(76, .medium, mono: true)
    let full = Type.outline(command, spec)
    let count = max(0, min(command.count, Int((prog(ft, At.command + 0.02, At.typed - At.command - 0.02) * Double(command.count)).rounded(.down))))
    let up = spring(t - At.enter, f: 3.2, z: 0.94)
    let centre = CGPoint(x: 960, y: 540 - 362 * up)
    c.group {
      c.scale(mixf(1, 0.62, up), about: centre)
      let origin = CGPoint(x: 960 - full.advance / 2, y: centre.y + full.capHeight / 2)
      let letters = Type.letters(command, spec)
      let shown = command.prefix(count).filter { $0 != " " }.count
      for (i, g) in letters.prefix(shown).enumerated() {
        c.mask(g.tex, g.rect.offsetBy(dx: origin.x, dy: origin.y), .solid(i == 0 ? Pal.muted : .white), local: g.rect)
      }
      if t < At.enter + 0.02 {
        let x = origin.x + (count > 0 ? Type.outline(String(command.prefix(count)), spec).advance : 0)
        c.rect(CGRect(x: x + 6, y: centre.y - 44, width: 40, height: 88), radius: 4, .solid(.white.alpha(0.85)))
      }
    }
    guard t >= At.none else { return }

    let none = T("none", 640)
    let slam = CGFloat(1 + 0.42 * (1 - spring(t - At.none, f: 4.0, z: 0.64)))
    let sw = prog(t, At.noneSweep, 0.8)
    c.group {
      if sw > 0 && sw < 1 {
        c.sweep = Sweep(pos: mixf(100, 2100, E.sineInOut(sw)), width: 90, strength: 0.75 * sin(.pi * sw), angle: 0.3)
      }
      c.word(none, at: c.inkAnchor(none, CGPoint(x: 960, y: 560)), .brand(none),
             scale: slam * drift(t, At.none, 0.02), alpha: appear(t, At.none, 0.025))
    }
    let flash = hit(t, At.none, attack: 0.012, decay: 14)
    if flash > 0.01 { c.fill(CGRect(x: 0, y: 0, width: 1920, height: 1080), .white.alpha(0.16 * flash)) }
    c.word(T("In a text-mode Linux.", 54, .semibold), at: CGPoint(x: 960, y: 920 + rise(t, At.noneNote, 34)), Pal.mutedOnDark,
           alpha: appear(t, At.noneNote, 0.15))
  }
}
