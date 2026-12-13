import SwiftUI

// notvm's mark: a not-equal sign in a rounded square, built from primitives that can each be
// moved on their own: one rounded square, two bars and one slash.

struct MarkGeom {
  var square: Box
  var bar1: Box          // top bar
  var bar2: Box          // bottom bar
  var slashA: CGPoint    // bottom end
  var slashB: CGPoint    // top end
  var thick: CGFloat

  /// The canonical mark centred on c, `s` the square's side, turned `rot` degrees.
  static func at(_ c: CGPoint, size s: CGFloat, rot: Double = 0) -> MarkGeom {
    let th = 0.094 * s
    let barLen = 0.5 * s, gap = 0.125 * s
    let sl = 0.33 * s, ang = 28.0 * .pi / 180
    let r = rot * .pi / 180, cr = cos(r), sr = sin(r)
    func R(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: c.x + x * cr - y * sr, y: c.y + x * sr + y * cr) }
    let dx = sin(ang) * sl, dy = cos(ang) * sl
    return MarkGeom(
      square: Box(c: c, w: s, h: s, r: 0.225 * s, rot: rot),
      bar1: Box(c: R(0, -gap), w: barLen, h: th, r: th / 2, rot: rot),
      bar2: Box(c: R(0, gap), w: barLen, h: th, r: th / 2, rot: rot),
      slashA: R(-dx, dy), slashB: R(dx, -dy), thick: th)
  }

  var slashPath: Path { capsule(slashA, slashB, thick) }
}

extension GraphicsContext {
  /// Draws the whole mark the usual way: blue square, paper bars, coral slash.
  func mark(_ g: MarkGeom, square: Color = K.blue, bars: Color = K.paper, slash: Color = K.coral, slashTrim: Double = 1) {
    fill(g.square.path, square)
    fill(g.bar1.path, bars)
    fill(g.bar2.path, bars)
    if slashTrim > 0.001 {
      fill(capsule(g.slashA, lerpPt(g.slashA, g.slashB, slashTrim), g.thick), slash)
    }
  }
}
