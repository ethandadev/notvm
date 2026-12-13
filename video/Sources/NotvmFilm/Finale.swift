import SwiftUI

// 07 / NOTVM (39.5 to 46 s). The mark alone on ink, breathing with a blue glow that pulses on the
// kick. It springs up; "notvm" rises letter by letter beneath it. The mark's lower bar slides out
// and stretches into an underline that follows the caret as the install line types itself;
// Return flashes it blue and the address rises from behind it. The end frame keeps moving until
// the slash flicks, the brackets close, and the film cuts to black.

enum Fin {
  static let start = 39.5
  static let rise = 40.0
  static let bar = 41.0
  static let typeAt = 41.2
  static let cps = 32.0
  static let enter = 42.5
  static let url = 43.0
  static let flick = 45.5

  static let install = "brew install --cask ethandadev/tap/notvm"
  static let monoSize: CGFloat = 38
  static var charW: CGFloat { monoSize * 0.6 }
  static var lineW: CGFloat { CGFloat(install.count) * charW }
  static var lineX: CGFloat { 960 - lineW / 2 }
  static let lineY: CGFloat = 806
  static let underY: CGFloat = 830
  static let nameBase: CGFloat = 700
  static let nameSize: CGFloat = 250

  static func markCenter(_ t: Double) -> CGPoint {
    let up = spring(t - rise, f: 2.2, z: 0.6)
    let bob = t >= 43.5 ? CGFloat(-3 * kickEnv(t, decay: 8)) : 0
    return CGPoint(x: 960, y: 540 - CGFloat(250 * up) + bob)
  }
  static func markSize(_ t: Double) -> CGFloat {
    CGFloat(mix(400, 280, E.cubicInOut(prog(t, rise, 0.5))))
  }
  static func typed(_ t: Double) -> Int { max(0, min(install.count, Int(((t - typeAt) * cps).rounded(.down)))) }
}

struct Finale: View {
  let t: Double

  var body: some View {
    Canvas { ctx, _ in draw(ctx) }
      .frame(width: 1920, height: 1080)
  }

  func cam() -> Cam {
    var c = baseCam(t)
    c.zoom *= CGFloat(1 + 0.05 * E.sineInOut(prog(t, Fin.bar, 1.6)) + 0.02 * prog(t, 43.5, 2.5))
    c.rot += 1.0 * sin(2 * .pi * 0.17 * (t - Fin.start))
    return c
  }

  func draw(_ ctx0: GraphicsContext) {
    var ctx = ctx0
    ctx.field(.indigo)
    var w = ctx
    w.camera(cam())
    let mc = Fin.markCenter(t), ms = Fin.markSize(t)
    // the pane of glass on the colour, as on the site's closing panel
    let pane = Path(roundedRect: CGRect(x: 360, y: 70, width: 1200, height: 940), cornerRadius: 64, style: .continuous)
    w.glass(pane, opacity: 0.07, shadow: 0.9, tint: .white)
    glow(w, mc, ms)
    ring(w, mc, ms)
    // the mark: rocking ±2°, breathing; the slash flicks at the end
    let rot = 2 * sin(2 * .pi * 0.25 * (t - Fin.start))
    let breathe = CGFloat(1 + 0.012 * sin(2 * .pi * 0.5 * (t - Fin.start)) + 0.015 * kickEnv(t, decay: 10))
    var g = MarkGeom.at(mc, size: ms * breathe, rot: rot)
    // the lower bar leaves and a new one grows in its place
    if t >= Fin.bar {
      let regrow = E.backOut(prog(t, Fin.bar + 0.12, 0.3))
      g.bar2.w *= CGFloat(regrow)
    }
    var m = w
    m.fill(g.square.path, K.blue)
    m.fill(g.bar1.path, K.paper)
    m.fill(g.bar2.path, K.paper)
    let flick = 12 * wobble(t, Fin.flick, f: 3, decay: 6) * (t >= Fin.flick ? 1 : 0)
    var sl = m
    sl.rotate(deg: flick, about: CGPoint(x: (g.slashA.x + g.slashB.x) / 2, y: (g.slashA.y + g.slashB.y) / 2))
    sl.fill(g.slashPath, K.coral)
    if t >= Fin.flick && t < Fin.flick + 0.3 {
      // the glint running up the slash
      let p = prog(t, Fin.flick, 0.25)
      let q = lerpPt(g.slashA, g.slashB, E.cubicInOut(p))
      var gl = sl
      gl.opacity = sin(.pi * p)
      gl.clip(to: g.slashPath)
      gl.fill(circle(q, g.thick * 1.2), K.white)
    }
    if t >= Fin.rise - 0.02 { name(w) }
    if t >= Fin.bar { installLine(w, g) }
    if t >= Fin.url - 0.05 { address(w) }
  }

  func glow(_ ctx: GraphicsContext, _ c: CGPoint, _ s: CGFloat) {
    let k = 0.6 + 0.4 * kickEnv(t, decay: 6)
    var g = ctx
    g.opacity = 0.55 * k
    g.addFilter(.blur(radius: 90))
    g.fill(circle(c, s * 0.62), K.blue)
  }

  func ring(_ ctx: GraphicsContext, _ c: CGPoint, _ s: CGFloat) {
    let ph = beatPhase(t, unit: beat).1
    var r = ctx
    r.opacity = 0.5 * (1 - ph)
    r.stroke(circle(c, s * 0.56 + CGFloat(220 * E.expoOut(ph))), K.blue, 2)
  }

  func name(_ ctx: GraphicsContext) {
    let w = Words.get("notvm", .compressed(900))
    ctx.word(w, size: Fin.nameSize, at: CGPoint(x: 960, y: Fin.nameBase), anchor: .center, color: K.paper) { i, _ in
      var l = LetterXf()
      let st = Fin.rise + 0.04 * Double(i)
      let u = spring(t - st, f: 2.6, z: 0.55)
      l.dy = CGFloat(0.9 * Double(Fin.nameSize) * (1 - u))
      l.rot = -10 * (1 - u)
      l.sy = CGFloat(0.72 + 0.28 * u)
      l.sx = CGFloat(1.12 - 0.12 * u)
      l.pivotY = 1
      l.hidden = t < st
      return l
    }
    // the baseline mask the letters rise from
  }

  func installLine(_ ctx: GraphicsContext, _ g: MarkGeom) {
    let n = Fin.typed(t)
    let caretX = Fin.lineX + CGFloat(n) * Fin.charW
    // the bar travels from the mark to the line and stretches to the caret
    let travel = E.expoInOut(prog(t, Fin.bar, 0.3))
    let fromBox = MarkGeom.at(Fin.markCenter(Fin.bar), size: Fin.markSize(Fin.bar)).bar2
    let endX = max(Fin.lineX + 40, caretX + 8)
    let toBox = Box(c: CGPoint(x: (Fin.lineX + endX) / 2, y: Fin.underY), w: endX - Fin.lineX, h: 6, r: 3, rot: 0)
    let press = t >= Fin.enter ? CGFloat(1 - 0.03 * hit(t, Fin.enter, attack: 0.02, decay: 12)) : 1
    var c = ctx
    c.scale(press, press, about: CGPoint(x: 960, y: Fin.lineY))
    let b = Box.lerp(fromBox, toBox, travel)
    let flash = t >= Fin.enter ? hit(t, Fin.enter, attack: 0.01, decay: 5) : 0
    c.fill(b.path, mixColorC(K.paper, K.blue, min(1, flash * 1.4)))
    if t >= Fin.typeAt {
      let s = String(Fin.install.prefix(n))
      if !s.isEmpty {
        // "brew" in blue, the rest in paper
        let head = String(s.prefix(4)), tail = String(s.dropFirst(4))
        c.word(Words.get(head, .mono(600)), size: Fin.monoSize, at: CGPoint(x: Fin.lineX, y: Fin.lineY), anchor: .left, color: K.blue)
        if !tail.isEmpty {
          c.word(Words.get(tail, .mono(500)), size: Fin.monoSize, at: CGPoint(x: Fin.lineX + 4 * Fin.charW, y: Fin.lineY), anchor: .left, color: K.paper)
        }
      }
      // block caret: solid while typing, blinking after
      let on = t < Fin.enter + 0.05 || (t - Fin.enter).truncatingRemainder(dividingBy: 0.5) < 0.3
      if on && t < Fin.url + 0.6 {
        c.fill(Path(CGRect(x: caretX + 2, y: Fin.lineY - Fin.monoSize * 0.74, width: Fin.charW - 4, height: Fin.monoSize * 0.92)), K.paper.opacity(0.9))
      }
    }
    // the sheen across the line on Return
    if t >= Fin.enter && t < Fin.enter + 0.4 {
      let p = E.cubicInOut(prog(t, Fin.enter, 0.35))
      let x = Fin.lineX - 100 + (Fin.lineW + 200) * CGFloat(p)
      var sh = c
      sh.clip(to: wordPath(Words.get(Fin.install, .mono(500)), size: Fin.monoSize, at: CGPoint(x: Fin.lineX, y: Fin.lineY), anchor: .left))
      sh.fill(Path(CGRect(x: x - 50, y: Fin.lineY - 40, width: 100, height: 60)), K.white.opacity(0.85))
    }
  }

  func address(_ ctx: GraphicsContext) {
    var c = ctx
    c.clip(to: Path(CGRect(x: 0, y: Fin.underY + 4, width: 1920, height: 400)))
    let u = E.quartOut(prog(t, Fin.url, 0.4))
    let y = Fin.underY + 78 - CGFloat(80 * (1 - u))
    c.word(Words.get("notvm.ethandadev.com", .pro(500)), size: 44, at: CGPoint(x: 960, y: y), anchor: .center, color: K.paper)
  }

  static func fieldAt(_ t: Double, _ p: CGPoint) -> Field { .indigo }
}
