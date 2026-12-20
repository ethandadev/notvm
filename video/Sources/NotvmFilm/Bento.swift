import AppKit
import simd

// 36.0 - 40.0: everything at once, the way a keynote ends: the laptop, large on the cut, settles
// into its place as the tiles fly in around it, a light crosses them, and they fold away into the
// end card.

enum Bento {
  static func cell(_ col: Int, _ row: Int, _ w: Int = 1, _ h: Int = 1) -> CGRect {
    CGRect(x: 56 + CGFloat(col) * 304, y: 48 + CGFloat(row) * 250, width: CGFloat(w) * 304 - 16, height: CGFloat(h) * 250 - 16)
  }

  typealias Tile = (rect: CGRect, draw: (Canvas, CGRect, Double, Double) -> Void)

  /// In the order they land.
  static let tiles: [Tile] = [
    (cell(2, 1, 2, 2), hero),
    (cell(0, 1, 2, 2), app),
    (cell(4, 0, 2), makers),
    (cell(2, 0), resume),
    (cell(0, 0, 2), systems),
    (cell(4, 1), reads),
    (cell(5, 1), palette),
    (cell(4, 2, 2), immersive),
    (cell(2, 3), rust),
    (cell(3, 3, 3), free),
    (cell(0, 3, 2), snapshots),
    (cell(3, 0), none),
  ]

  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = .black
    let gather = E.expoIn(prog(t, At.collapse, At.end - At.collapse))
    let sw = prog(t, At.bentoSweep, 0.95)
    // the hero is drawn last, over the tiles that arrive while it is still large
    for i in Array(tiles.indices.dropFirst()) + [0] {
      let tile = tiles[i]
      // the hero is there on the cut; the others follow, a sixteenth apart
      let t0 = At.bento + Double(i) * At.tileStep
      if t < t0 - 1e-6 { continue }
      let s = i == 0 ? spring(t - t0 - 0.06, f: 2.3, z: 0.9) : spring(t - t0, f: 3.0, z: 0.76)
      let r = tile.rect
      let centre = CGPoint(x: r.midX, y: r.midY)
      var out = CGPoint(x: centre.x - mid.x, y: (centre.y - mid.y) * 1.5)
      let len = max(1, hypot(out.x, out.y))
      out = i == 0 ? .zero : CGPoint(x: out.x / len, y: out.y / len)
      let dx = out.x * 620 * CGFloat(1 - s), dy = out.y * 620 * CGFloat(1 - s)
      let size = i == 0 ? 2.25 - 1.25 * s : 0.74 + 0.26 * s
      c.group {
        c.alpha((i == 0 ? 1 : appear(t, t0, 0.09)) * (1 - prog(t, At.end - 0.09, 0.08)))
        c.translate(dx + (mid.x - centre.x) * CGFloat(gather), dy + (mid.y - centre.y) * CGFloat(gather))
        c.scale(CGFloat(size * (1 - 0.86 * gather)), about: centre)
        if sw > 0 && sw < 1 {
          c.sweep = Sweep(pos: mixf(-200, 2500, E.sineInOut(sw)), width: 130, strength: 0.18 * sin(.pi * sw), angle: 0.42)
        }
        ground(c, r)
        tile.draw(c, r, t - t0, ft)
      }
    }
  }

  private static func ground(_ c: Canvas, _ r: CGRect) {
    c.rect(r, radius: 36, n: 2.7, .linear(CGPoint(x: r.midX, y: r.minY), CGPoint(x: r.midX, y: r.maxY), [.hex(0x1b1b1e), .hex(0x121214)]))
    c.rect(r, radius: 36, n: 2.7, .linear(CGPoint(x: r.midX, y: r.minY), CGPoint(x: r.midX, y: r.maxY), [.white.alpha(0.16), .white.alpha(0.03)]), ring: 1.6)
  }

  private static let soft = RGBA.hex(0xd2d2d7)

  private static func label(_ c: Canvas, _ s: String, _ r: CGRect, _ y: CGFloat, size: CGFloat = 32, _ color: RGBA = soft) {
    c.word(T(s, size, .semibold), at: CGPoint(x: r.midX, y: y), color)
  }

  private static func big(_ c: Canvas, _ s: String, _ size: CGFloat, _ p: CGPoint, gradient: Bool = true) {
    let sp = T(s, size)
    c.word(sp, at: p, gradient ? .brand(sp) : .solid(.white))
  }

  static func hero(_ c: Canvas, _ r: CGRect, _ u: Double, _ ft: Double) {
    c.rect(r, radius: 36, n: 2.7, .radial(CGPoint(x: r.midX, y: r.maxY - 40), 0, 420, [.rgb(120, 82, 200, 0.42), .rgb(120, 82, 200, 0)]))
    var p = Pose(lid: 9, pitch: -9, yaw: -22 + 9 * min(3.5, u), zoom: 0.5, cx: Double(r.midX), cy: Double(r.midY) + 118)
    p.persp = 2200
    var state = MacState(pose: p)
    state.screen = { s in s.image(Art.linux.tex, CGRect(x: 0, y: 0, width: Mac.screenW, height: Mac.screenH)) }
    state.reflection = 0.2
    c.laptop(state)
  }

  /// The app's All Machines page, as it is today.
  static func app(_ c: Canvas, _ r: CGRect, _ u: Double, _ ft: Double) {
    let w = r.width - 40
    let h = r.height - 96
    let full = w * Art.overview.size.height / Art.overview.size.width
    c.image(Art.overview.tex, CGRect(x: r.minX + 20, y: r.minY + 20, width: w, height: h), radius: 22,
            crop: CGRect(x: 0, y: 0, width: 1, height: h / full))
    label(c, "A real Mac app.", r, r.maxY - 28, size: 36, .white)
  }

  static func systems(_ c: Canvas, _ r: CGRect, _ u: Double, _ ft: Double) {
    let w: CGFloat = 232, h: CGFloat = 145
    c.image(Art.linux.tex, CGRect(x: r.midX - w - 8, y: r.minY + 20, width: w, height: h), radius: 14)
    c.image(Art.windows.tex, CGRect(x: r.midX + 8, y: r.minY + 20, width: w, height: h), radius: 14)
    label(c, "Linux and Windows 11", r, r.maxY - 34, size: 36, .white)
  }

  static func resume(_ c: Canvas, _ r: CGRect, _ u: Double, _ ft: Double) {
    big(c, "0.4 s", 92, CGPoint(x: r.midX, y: r.midY - 34))
    label(c, "to resume an", r, r.maxY - 74, size: 32)
    label(c, "idle machine", r, r.maxY - 34, size: 32)
  }

  static func none(_ c: Canvas, _ r: CGRect, _ u: Double, _ ft: Double) {
    big(c, "none", 100, CGPoint(x: r.midX, y: r.midY - 40))
    label(c, "in a text-mode", r, r.maxY - 74, size: 32)
    label(c, "Linux", r, r.maxY - 34, size: 32)
  }

  static func makers(_ c: Canvas, _ r: CGRect, _ u: Double, _ ft: Double) {
    big(c, "ThinkPad.", 108, CGPoint(x: r.midX, y: r.midY - 30), gradient: false)
    label(c, "Dell, HP, ASUS, Framework, or yours", r, r.maxY - 42, size: 31)
  }

  static func reads(_ c: Canvas, _ r: CGRect, _ u: Double, _ ft: Double) {
    big(c, "118,000", 68, CGPoint(x: r.midX, y: r.midY - 34))
    label(c, "4 KiB reads/s,", r, r.maxY - 74, size: 30)
    label(c, "one at a time", r, r.maxY - 36, size: 30)
  }

  static func palette(_ c: Canvas, _ r: CGRect, _ u: Double, _ ft: Double) {
    big(c, "⌘K", 112, CGPoint(x: r.midX, y: r.midY - 34))
    label(c, "Command palette", r, r.maxY - 46, size: 30)
  }

  static func immersive(_ c: Canvas, _ r: CGRect, _ u: Double, _ ft: Double) {
    big(c, "Immersive.", 90, CGPoint(x: r.midX, y: r.minY + 78), gradient: false)
    for (i, k) in ["⌃", "⌥", "⏎"].enumerated() {
      let kr = CGRect(x: r.midX - 126 + CGFloat(i) * 92, y: r.maxY - 92, width: 68, height: 68)
      c.rect(kr, radius: 16, n: 2.6, .linear(CGPoint(x: kr.midX, y: kr.minY), CGPoint(x: kr.midX, y: kr.maxY), [.hex(0x0a84ff), .hex(0x0057b0)]))
      let s = T(k, 36, .semibold)
      c.word(s, at: c.inkAnchor(s, CGPoint(x: kr.midX, y: kr.midY)), .white)
    }
  }

  static func rust(_ c: Canvas, _ r: CGRect, _ u: Double, _ ft: Double) {
    big(c, "Rust.", 96, CGPoint(x: r.midX, y: r.midY - 28), gradient: false)
    label(c, "from scratch", r, r.maxY - 44, size: 34)
  }

  static func free(_ c: Canvas, _ r: CGRect, _ u: Double, _ ft: Double) {
    big(c, "Free.", 116, CGPoint(x: r.midX, y: r.midY - 36))
    label(c, "and open source", r, r.maxY - 48, size: 42, .white)
  }

  static func snapshots(_ c: Canvas, _ r: CGRect, _ u: Double, _ ft: Double) {
    let w: CGFloat = 188, h: CGFloat = 118
    for i in (0..<3).reversed() {
      let k = CGFloat(i)
      let q = CGRect(x: r.midX - w / 2 - 34 + k * 34, y: r.minY + 46 - k * 14, width: w, height: h)
      c.rect(q.offsetBy(dx: 0, dy: 8), radius: 12, .solid(.black.alpha(0.5)), soft: 10)
      c.image(Art.linux.tex, q, radius: 12)
      c.rect(q, radius: 12, .solid(.white.alpha(0.35)), ring: 1.5)
    }
    label(c, "Snapshots and a timeline", r, r.maxY - 30, size: 34, .white)
  }
}
