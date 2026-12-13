import SwiftUI

// 06 / DASHBOARD (34.5 to 39.5 s). Everything the film showed comes back as a living layout on
// dotted paper: the disguise card still shuffling serials, the 0.4 s bar looping, the speed card,
// the keyframe timeline, a toggle, rhythm bars and "From scratch." Cards fly in on eighths, a
// cursor flips the toggle to E-CORES, the cards wave-flip to solid colours, collapse into the
// primitives of the mark, and the slash strikes: ≠.

struct DCard {
  let rect: CGRect
  let front: Color
  let back: Color
  let arrive: Double
  let from: CGPoint        // where it flies in from
  let spin: Double
}

enum Dash {
  static let start = 34.5
  static let cards: [DCard] = [
    DCard(rect: CGRect(x: 140, y: 140, width: 500, height: 300), front: K.white, back: K.coral, arrive: 34.5, from: CGPoint(x: -500, y: -300), spin: -30),       // 0 spec
    DCard(rect: CGRect(x: 670, y: 140, width: 500, height: 190), front: K.blue, back: K.blue, arrive: 34.625, from: CGPoint(x: 900, y: -500), spin: 24),       // 1 0.4 s
    DCard(rect: Spd.slot, front: K.white, back: K.blue, arrive: 34.0, from: CGPoint(x: 1490, y: 350), spin: 0),                                                 // 2 speed (already here)
    DCard(rect: CGRect(x: 670, y: 360, width: 500, height: 200), front: K.ink, back: K.blue, arrive: 34.75, from: CGPoint(x: 2300, y: 500), spin: 36),         // 3 toggle
    DCard(rect: CGRect(x: 140, y: 470, width: 500, height: 250), front: K.pink, back: K.pink, arrive: 34.875, from: CGPoint(x: -500, y: 700), spin: -26),     // 4 rhythm
    DCard(rect: CGRect(x: 670, y: 590, width: 1110, height: 350), front: K.purple, back: K.coral, arrive: 35.0, from: CGPoint(x: 1300, y: 1600), spin: 20),  // 5 timeline
    DCard(rect: CGRect(x: 140, y: 750, width: 500, height: 190), front: K.paper, back: K.blue, arrive: 35.125, from: CGPoint(x: -400, y: 1500), spin: -38),    // 6 from scratch
  ]
  static let flipAt = 37.5
  static let collapse = 38.0
  static let swirl = 38.5
  static let strike = 39.0
  static let markC = CGPoint(x: 960, y: 540)
  static let markS: CGFloat = 420

  /// What each card collapses into: 0 square, 1 bar1, 2 bar2, 3 slash.
  static let roles = [1, 0, 0, 0, 0, 3, 2]

  static func field(_ t: Double) -> Field { .paper }
}

struct Dashboard: View {
  let t: Double

  var body: some View {
    Canvas { ctx, _ in draw(ctx) }
      .frame(width: 1920, height: 1080)
  }

  func cam() -> Cam {
    var c = baseCam(t)
    // tilted 8 degrees, turning level as the cards land
    c.rot += 8 * (1 - E.cubicInOut(prog(t, Dash.start, 1.0)))
    // drifting diagonally with a roll, gliding back to centre as the mark forms
    let d = max(0, min(t, Dash.collapse) - 35.5)
    let home = 1 - E.cubicInOut(prog(t, Dash.collapse, 0.9))
    c.x -= CGFloat(40 * d * home); c.y -= CGFloat(22 * d * home)
    c.rot += 3 * sin(.pi * clamp01(d / 2.0)) * (t < Dash.collapse ? 1 : 1 - prog(t, Dash.collapse, 0.4))
    // push toward "From scratch."
    let push = E.cubicInOut(prog(t, 36.5, 1.0)) * (1 - E.cubicInOut(prog(t, Dash.collapse, 0.4)))
    c.zoom *= CGFloat(1 + 0.08 * push)
    c.pivot = CGPoint(x: mix(960, 600, push), y: mix(540, 760, push))
    // the roll unwinds as the mark forms
    if t >= Dash.collapse { c.rot += 8 * (1 - E.cubicInOut(prog(t, Dash.swirl - 0.2, 0.6))) * E.cubicOut(prog(t, Dash.collapse, 0.3)) }
    if t >= Dash.strike { c.zoom *= CGFloat(1 + 0.06 * wobble(t, Dash.strike, f: 3, decay: 7)) }
    // after the strike the camera eases back, so the mark is the end card's size on the cut
    c.zoom *= CGFloat(1 - (1 - 400.0 / Double(Dash.markS)) * E.sineInOut(prog(t, Dash.strike + 0.08, 0.42)))
    return c
  }

  func draw(_ ctx0: GraphicsContext) {
    var ctx = ctx0
    ctx.field(.paper, breathe: 0.5 + 0.5 * sin(2 * .pi * t))
    var w = ctx
    w.camera(cam())
    dots(w)
    if t < Dash.collapse + 0.45 { appWindow(w) }
    if t < Dash.collapse {
      for (i, c) in Dash.cards.enumerated() { card(w, i, c) }
      cursor(w)
    } else {
      primitives(w)
    }
    // the one-frame flash on the strike
    if t >= Dash.strike && t < Dash.strike + 1 / 60.0 {
      ctx0.fill(Path(CGRect(x: 0, y: 0, width: 1920, height: 1080)), K.paper.opacity(0.6))
    }
  }

  /// The app's own window, the board the cards are laid on: it lands first and the cards fly in
  /// around it, then it is pulled into the centre with them.
  func appWindow(_ ctx: GraphicsContext) {
    let img = Assets.pic("app.png")
    let land = spring(t - 34.0, f: 1.8, z: 0.7)
    let out = E.expoIn(prog(t, Dash.collapse, 0.42))
    let breathe: Double = 1 + 0.025 * sin(2 * .pi * 0.35 * t)
    let grow: Double = (0.55 + 0.5 * land) * (1 - out) * breathe
    let s = CGFloat(grow)
    guard s > 0.01 else { return }
    var c = ctx
    let tx: CGFloat = 960 + CGFloat(8 * sin(2 * .pi * 0.21 * t))
    let ty: CGFloat = 560 + CGFloat(300 * (1 - land))
    c.translateBy(x: tx, y: ty)
    let tilt: Double = -3 + 5 * (1 - land) + 1.5 * sin(2 * .pi * 0.17 * t)
    c.rotate(by: .degrees(tilt))
    c.scaleBy(x: s, y: s)
    let r = CGRect(x: -700, y: -492, width: 1400, height: 983)
    let shape = Path(roundedRect: r, cornerRadius: 40, style: .continuous)
    var sh = c
    sh.addFilter(.shadow(color: .black.opacity(0.22), radius: 50, x: 0, y: 34))
    sh.fill(shape, K.white)
    var cc = c
    cc.clip(to: shape)
    cc.draw(Image(decorative: img, scale: 1), in: r)
  }

  func dots(_ ctx: GraphicsContext) {
    var p = Path()
    let fade = 1 - E.cubicIn(prog(t, Dash.collapse, 0.5)) * 0.6
    var y: CGFloat = -200
    while y < 1300 {
      var x: CGFloat = -200
      while x < 2200 { p.addEllipse(in: CGRect(x: x - 1.6, y: y - 1.6, width: 3.2, height: 3.2)); x += 40 }
      y += 40
    }
    ctx.fill(p, K.ink.opacity(0.13 * fade))
  }

  // MARK: cards

  /// A card's centre, rotation, scale and flip (0 front, 1 back) at t.
  func pose(_ i: Int, _ c: DCard) -> (CGPoint, Double, CGFloat, Double) {
    let center = CGPoint(x: c.rect.midX, y: c.rect.midY)
    var p = center, rot = 0.0, s: CGFloat = 1
    if i != 2 {
      let u = spring(t - c.arrive, f: 2.0, z: 0.62)
      let ctrl = CGPoint(x: (c.from.x + center.x) / 2 + (c.from.y - center.y) * 0.25, y: (c.from.y + center.y) / 2 - (c.from.x - center.x) * 0.25)
      let e = clamp01(u)
      p = bez2(c.from, ctrl, center, e)
      p = CGPoint(x: p.x + (center.x - p.x) * CGFloat(u - e), y: p.y + (center.y - p.y) * CGFloat(u - e))
      rot = c.spin * (1 - u)
      s = CGFloat(0.8 + 0.2 * u)
    }
    // bob after landing
    if t > c.arrive + 0.5 { p.y += CGFloat(6 * sin(2 * .pi * 0.5 * (t - c.arrive) + Double(i))) }
    let order = c.rect.midX / 1920
    let flip = E.cubicInOut(prog(t, Dash.flipAt + 0.05 * Double(order * 6), 0.3))
    return (p, rot, s, flip)
  }

  func card(_ ctx: GraphicsContext, _ i: Int, _ c: DCard) {
    if t < c.arrive && i != 2 { return }
    let (p, rot, s, flip) = pose(i, c)
    let w = c.rect.width, h = c.rect.height
    var g = ctx
    g.translateBy(x: p.x, y: p.y)
    g.rotate(by: .degrees(rot))
    let fx = CGFloat(abs(cos(Double.pi * flip)))
    g.scaleBy(x: s * max(0.001, fx), y: s * CGFloat(1 + 0.06 * sin(Double.pi * flip)))
    let local = CGRect(x: -w / 2, y: -h / 2, width: w, height: h)
    let shape = Path(roundedRect: local, cornerRadius: 28, style: .continuous)
    let landed = clamp01((t - c.arrive) / 0.4)
    var sh = g
    sh.addFilter(.shadow(color: .black.opacity(0.08 + 0.1 * landed), radius: CGFloat(10 + 24 * landed), x: 0, y: CGFloat(6 + 16 * landed)))
    let back = flip > 0.5
    sh.fill(shape, back ? c.back : c.front)
    if back { return }
    var cc = g
    cc.clip(to: shape)
    cc.translateBy(x: -w / 2, y: -h / 2)
    content(cc, i, CGRect(x: 0, y: 0, width: w, height: h))
  }

  func content(_ c: GraphicsContext, _ i: Int, _ r: CGRect) {
    let pad: CGFloat = 34
    switch i {
    case 0:
      c.word(Words.get("LENOVO", .compressed(900)), size: 120, at: CGPoint(x: pad, y: 170), anchor: .left, color: K.ink)
      c.fill(Path(CGRect(x: pad, y: 186, width: textWidth("LENOVO", .compressed(900), size: 120), height: 8)), K.coral)
      let pool = Array("ABCDEFGHJKLMNPQRSTUVWXYZ0123456789")
      let tick = Int(t * 24)
      var s = ""
      for k in 0..<8 { s.append(pool[Int(hash01(k, tick, 9) * Double(pool.count))]) }
      c.word(Words.get(s, .mono(600)), size: 46, at: CGPoint(x: pad, y: 262), anchor: .left, color: K.ink.opacity(0.75))
    case 1:
      c.word(Words.get("0.4", .serif(420)), size: 96, at: CGPoint(x: pad, y: 128), anchor: .left, color: K.paper)
      c.word(Words.get("s", .serifItalic(420)), size: 96, at: CGPoint(x: pad + textWidth("0.4", .serif(420), size: 96) + 2, y: 128), anchor: .left, color: K.paper.opacity(0.85))
      let f = CGFloat(clamp01((t - 34.6).truncatingRemainder(dividingBy: 1.0) / 0.4))
      let bar = CGRect(x: pad, y: r.height - pad - 14, width: r.width - 2 * pad, height: 14)
      c.fill(Path(roundedRect: bar, cornerRadius: 7), K.paper.opacity(0.3))
      c.fill(Path(roundedRect: CGRect(x: bar.minX, y: bar.minY, width: bar.width * f, height: 14), cornerRadius: 7), K.paper)
    case 2:
      SpeedCard.content(c, rect: r, t: t, map: { $0 })
    case 3:
      let on = spring(t - 36.0, f: 3.2, z: 0.45)
      let track = CGRect(x: pad, y: 88, width: 190, height: 84)
      c.fill(Path(roundedRect: track, cornerRadius: 42), mixColorC(K.paper.opacity(0.2), K.blue, clamp01(on)))
      let kx = track.minX + 42 + CGFloat(on) * 106
      c.fill(circle(CGPoint(x: kx, y: track.midY), 34), K.paper)
      let txt = t < 36.0 ? "OFF" : "E-CORES"
      let pop = t < 36.0 ? 1 : E.backOut(prog(t, 36.0, 0.2), 2)
      var tc = c
      tc.scale(CGFloat(pop), CGFloat(pop), about: CGPoint(x: 260, y: 140))
      tc.word(Words.get(txt, .compressed(900)), size: 78, at: CGPoint(x: 260, y: 158), anchor: .left, color: K.paper)
    case 4:
      for k in 0..<10 {
        let ph = Double(k) * 0.7
        let v = 0.25 + 0.75 * abs(sin(.pi * (t / 0.25) + ph)) * (0.6 + 0.4 * kickEnv(t))
        let hh = CGFloat(v) * (r.height - 110)
        c.fill(Path(roundedRect: CGRect(x: pad + CGFloat(k) * 43, y: r.height - pad - hh, width: 30, height: hh), cornerRadius: 10), K.ink)
      }
    case 5:
      let y: CGFloat = r.height - 110
      c.fill(Path(CGRect(x: pad, y: y - 1.5, width: r.width - 2 * pad, height: 3)), K.paper.opacity(0.8))
      var tk = Path()
      var x = pad
      var k = 0
      while x < r.width - pad { tk.addRect(CGRect(x: x - 1, y: y - (k % 4 == 0 ? 30 : 14) - 10, width: 2, height: k % 4 == 0 ? 30 : 14)); x += 28; k += 1 }
      c.fill(tk, K.paper.opacity(0.6))
      let keys: [CGFloat] = [0.14, 0.33, 0.52, 0.71]
      for (n, kx) in keys.enumerated() {
        let at = n < 3 ? 35.2 + 0.125 * Double(n) : 36.5
        if t < at { continue }
        let pop = E.backOut(prog(t, at, 0.22), 3)
        c.fill(diamond(CGPoint(x: pad + (r.width - 2 * pad) * kx, y: y), 18 * CGFloat(pop)), K.paper)
      }
      let ph = pad + (r.width - 2 * pad) * CGFloat(0.08 + 0.75 * ((t - 35.0) / 2.5).truncatingRemainder(dividingBy: 1))
      Snap.playhead(c, x: ph, y: y, height: 130, color: K.coral)
    default:
      c.word(Words.get("From scratch.", .serifItalic(400)), size: 86, at: CGPoint(x: pad, y: r.height / 2 + 28), anchor: .left, color: K.ink)
    }
  }

  /// A pointer that glides card to card and clicks the toggle on 36.0.
  func cursor(_ ctx: GraphicsContext) {
    guard t >= 35.4 && t < Dash.flipAt else { return }
    let keys: [(Double, CGPoint)] = [(35.4, CGPoint(x: 1500, y: 980)), (35.75, CGPoint(x: 420, y: 330)), (35.97, CGPoint(x: 815, y: 460)),
                                     (36.4, CGPoint(x: 815, y: 460)), (36.9, CGPoint(x: 1600, y: 420)), (37.4, CGPoint(x: 560, y: 860))]
    var p = keys[0].1
    for k in 1..<keys.count where t >= keys[k - 1].0 {
      let u = E.cubicInOut(prog(t, keys[k - 1].0, keys[k].0 - keys[k - 1].0))
      p = lerpPt(keys[k - 1].1, keys[k].1, u)
    }
    let press = CGFloat(hit(t, 36.0, attack: 0.02, decay: 12))
    var c = ctx
    c.translateBy(x: p.x, y: p.y)
    c.scaleBy(x: 1.6 * (1 - 0.15 * press), y: 1.6 * (1 - 0.15 * press))
    var a = Path()
    a.move(to: .zero); a.addLine(to: CGPoint(x: 0, y: 34)); a.addLine(to: CGPoint(x: 9, y: 26)); a.addLine(to: CGPoint(x: 15, y: 39))
    a.addLine(to: CGPoint(x: 21, y: 36)); a.addLine(to: CGPoint(x: 15, y: 24)); a.addLine(to: CGPoint(x: 27, y: 24)); a.closeSubpath()
    var s = c
    s.addFilter(.shadow(color: .black.opacity(0.3), radius: 4, x: 0, y: 3))
    s.fill(a, K.ink)
    c.stroke(a, K.paper, 2)
    if press > 0.02 {
      var r = ctx
      r.opacity = Double(press)
      r.stroke(circle(p, 20 + 40 * (1 - press)), K.blue, 3)
    }
  }

  // MARK: the collapse into the mark

  func primitives(_ ctx: GraphicsContext) {
    let g = MarkGeom.at(Dash.markC, size: Dash.markS)
    let col = E.cubicIn(prog(t, Dash.collapse, 0.42))
    let sw = E.cubicInOut(prog(t, Dash.swirl - 0.1, 0.5))
    // where the slash waits, cocked, before the strike
    let cockA = CGPoint(x: g.slashA.x + 330, y: g.slashA.y - 300), cockB = CGPoint(x: g.slashB.x + 520, y: g.slashB.y - 330)
    let strike = E.expoIn(prog(t, Dash.strike - 0.09, 0.09))
    // targets
    let slashBox: Box = {
      let a = lerpPt(cockA, g.slashA, strike), b = lerpPt(cockB, g.slashB, strike)
      let c = CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2)
      let len = hypot(b.x - a.x, b.y - a.y) + g.thick
      let ang = atan2(Double(b.y - a.y), Double(b.x - a.x)) * 180 / .pi
      return Box(c: c, w: len, h: g.thick, r: g.thick / 2, rot: ang)
    }()
    var layers: [(Int, Box, Color)] = []
    for (i, c) in Dash.cards.enumerated() {
      let (p, rot, s, _) = pose(i, c)
      let from = Box(c: p, w: c.rect.width * s, h: c.rect.height * s, r: 28, rot: rot)
      let role = Dash.roles[i]
      var target: Box
      var colour: Color
      switch role {
      case 0: target = g.square; colour = K.blue
      case 1: target = g.bar1; colour = K.paper
      case 2: target = g.bar2; colour = K.paper
      default: target = slashBox; colour = K.coral
      }
      // swirl: on the way in each primitive comes round an arc about the centre
      let swirlRot = (1 - sw) * (role == 3 ? -70 : 50)
      var b = Box.lerp(from, target, col)
      let ca = cos(swirlRot * .pi / 180), sa = sin(swirlRot * .pi / 180)
      let d = CGPoint(x: b.c.x - Dash.markC.x, y: b.c.y - Dash.markC.y)
      if col >= 1 && role != 3 {
        b.c = CGPoint(x: Dash.markC.x + d.x * CGFloat(ca) - d.y * CGFloat(sa), y: Dash.markC.y + d.x * CGFloat(sa) + d.y * CGFloat(ca))
        b.rot += swirlRot
      }
      if role == 3 && col >= 1 { b = slashBox }
      let c0 = role == 3 ? c.back : c.back
      layers.append((role, b, mixColorC(c0, colour, col)))
    }
    // the square first, then bars, then the slash
    var m = ctx
    if t >= Dash.strike {
      let ov = CGFloat(1 + 0.06 * wobble(t, Dash.strike, f: 4, decay: 8))
      m.scale(ov, ov, about: Dash.markC)
    }
    for role in [0, 1, 2, 3] {
      for l in layers where l.0 == role { m.fill(l.1.path, l.2) }
    }
    // shockwave ring
    if t >= Dash.strike {
      let p = prog(t, Dash.strike, 0.5)
      var r = ctx
      r.opacity = 1 - p
      r.stroke(circle(Dash.markC, Dash.markS * 0.6 + 700 * CGFloat(E.expoOut(p))), K.blue, CGFloat(10 * (1 - p)) + 1)
    }
  }

  static func fieldAt(_ t: Double, _ p: CGPoint) -> Field { .paper }
}
