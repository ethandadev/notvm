import SwiftUI

// 01 / DISGUISE (4 to 11 s). "VM" slams in on the blue and the slash that survived the dive cuts
// it, and the frame, in two. A spec card flies in with slot reels that clack onto LENOVO,
// X1 CARBON and a made-up serial, flips through four more identities, and shrinks into a terminal
// caret. "$ systemd-detect-virt" types itself; the answer "none" erupts to fill the frame, its o
// becomes a disc of orbiting dots, the other letters fall away and the disc swallows the frame.

enum Dis {
  // the cut that splits the frame
  static let cutA = CGPoint(x: 960 + 0.4695 * 900, y: 540 - 0.8829 * 900)   // top right
  static let cutB = CGPoint(x: 960 - 0.4695 * 900, y: 540 + 0.8829 * 900)   // bottom left
  static let splitAt = 4.56

  // the card
  static let cardW: CGFloat = 1280, cardH: CGFloat = 640
  static let rowsY: [CGFloat] = [-196, 0, 196]
  static let valueX: CGFloat = -cardW / 2 + 330
  static let keyX: CGFloat = -cardW / 2 + 74
  static let valueSize: CGFloat = 150
  static let itemH: CGFloat = 168
  static let center = CGPoint(x: 960, y: 560)

  // identities: the reels land on the first; the flips bring the rest
  static let makers = ["LENOVO", "DELL", "HP", "ASUS", "FRAMEWORK", "LENOVO"]
  static let models = ["X1 CARBON", "XPS 13", "ELITEBOOK", "ZENBOOK 14", "LAPTOP 13", "X1 CARBON"]
  static let serials = ["PF4K2Q9X", "7H2LMQ3", "5CG3194TQ", "N4NRKD02", "FRAJ8C2P", "PF4K2Q9X"]
  static let junk = ["GENERIC", "VIRTUAL", "0000", "DEFAULT", "UNKNOWN", "QX-00", "NONE", "TO BE FILLED", "000000", "VIRT-1"]
  static let flips: [Double] = [7.0, 7.25, 7.5, 7.75, 8.0]
  static let flipFields: [Field] = [.pink, .paper, .purple, .paper, .ink]

  // the terminal
  static let mono: CGFloat = 84
  static let charW: CGFloat = 84 * 0.6
  static let command = "$ systemd-detect-virt"
  static var lineX: CGFloat { 960 - CGFloat(command.count + 1) * charW / 2 }
  static let lineY: CGFloat = 470
  static let typeAt = 8.3
  static let cps = 40.0
  static let returnAt = 9.0

  // the answer
  static let noneSize: CGFloat = 880
  static let noneBaseline: CGFloat = 540 + 0.534 * 880 / 2
  static let eruptAt = 9.5

  static func field(_ t: Double) -> Field {
    if t < splitAt { return .bluePop }
    var f = Field.paper
    for (i, ft) in flips.enumerated() where t >= ft { f = flipFields[i] }
    if t >= 10.0 { f = .coral }
    return f
  }
}

struct Disguise: View {
  let t: Double

  var body: some View {
    Canvas { ctx, _ in draw(ctx) }
      .frame(width: 1920, height: 1080)
  }

  func cam() -> Cam {
    var c = baseCam(t)
    // drift right through the VM shot
    c.x -= CGFloat(40 * (min(t, Dis.splitAt) - 4.0))
    // the card: pan down a row on 6.0 and roll a degree
    let pan = E.cubicInOut(prog(t, 5.95, 0.45))
    c.y -= CGFloat(110 * pan) - CGFloat(110 * E.cubicInOut(prog(t, 6.9, 0.5)))
    c.rot += 1.0 * pan
    // a roll per flip, alternating
    for (i, ft) in Dis.flips.enumerated() where t >= ft - 0.1 {
      c.rot += (i % 2 == 0 ? 2 : -2) * wobble(t, ft - 0.1, f: 1.8, decay: 5)
    }
    // the terminal: a slow push with a roll
    let push = E.sineInOut(prog(t, 8.1, 1.4))
    if t >= 8.1 && t < 9.5 {
      c.zoom *= CGFloat(1 + 0.06 * push)
      c.rot += 1.5 * push
    }
    if t >= 9.5 && t < 10.0 {
      c.zoom *= CGFloat(1.06 - 0.06 * E.expoOut(prog(t, 9.5, 0.3)))
      c.rot += 1.5 * (1 - E.expoOut(prog(t, 9.5, 0.4)))
    }
    return c
  }

  func draw(_ ctx0: GraphicsContext) {
    var ctx = ctx0
    let c = cam()
    if t < Dis.splitAt {
      ctx.field(.bluePop)
      var w = ctx
      w.camera(c)
      vm(w)
      slashStroke(ctx0)
      return
    }
    ctx.field(Dis.field(t), breathe: 0.5 + 0.5 * sin(2 * .pi * t))
    if t < 8.12 {
      // the real desktops behind the card, one per identity: Linux, then Windows, Linux...
      let ident = identity()
      let img = ident % 2 == 0 ? Assets.linux! : Assets.windows!
      ctx.backdrop(img, cam: c, scale: 1.3 + CGFloat(0.04 * (t - 4.56)), blur: 16, veil: 0.18)
    }
    var w = ctx
    w.camera(c)
    if t < 8.4 { card(w, c) }
    if t >= 8.12 && t < 9.9 { terminal(w) }
    if t >= Dis.eruptAt { answer(w) }
    if t < Dis.splitAt + 0.5 { split(ctx0, c) }
  }

  // MARK: VM and the cut

  /// VM's letter transforms: slammed in from z, tilted, breathing on the kick.
  func vmXf(_ i: Int) -> LetterXf {
    var l = LetterXf()
    l.rot = i == 0 ? -8 : 6
    l.dy = CGFloat(-10 * kickEnv(t)) * (i == 0 ? 1 : 0.6)
    return l
  }

  func vm(_ ctx: GraphicsContext) {
    let p = prog(t, 4.0, 0.2)
    let s = 1 + 2 * (1 - E.quartOut(p)) - 0.04 * wobble(t, 4.2, f: 5, decay: 9) * (t > 4.2 ? 1 : 0)
    var c = ctx
    c.scale(CGFloat(s), CGFloat(s), about: CGPoint(x: 960, y: 540))
    let w = Words.get("VM", .compressed(900))
    c.word(w, size: 760, at: CGPoint(x: 960, y: 540 + 0.705 * 760 / 2), color: K.paper) { i, _ in vmXf(i) }
  }

  /// The slash that rode the dive: it retracts to a cocked dash, then swipes along the cut.
  func slashStroke(_ ctx: GraphicsContext) {
    let dir = CGPoint(x: Dis.cutA.x - Dis.cutB.x, y: Dis.cutA.y - Dis.cutB.y)
    let L = hypot(dir.x, dir.y)
    let u = CGPoint(x: dir.x / L, y: dir.y / L)
    if t < 4.45 {
      // from the frame-wide diagonal to a short dash high on the right
      let r = E.expoOut(prog(t, 4.0, 0.16))
      let cA = CGPoint(x: 960, y: 540), cB = CGPoint(x: 1530, y: 210)
      let cc = lerpPt(cA, cB, r)
      let len = CGFloat(mix(2600, 150, r)) + CGFloat(10 * sin(2 * .pi * 4 * t))
      let th = CGFloat(mix(16, 24, r))
      ctx.fill(capsule(CGPoint(x: cc.x - u.x * len / 2, y: cc.y - u.y * len / 2), CGPoint(x: cc.x + u.x * len / 2, y: cc.y + u.y * len / 2), th), K.coral)
      return
    }
    // the swipe: head races ahead on expo-out, tail follows on expo-in
    let p = prog(t, 4.45, 0.15)
    let a = CGPoint(x: Dis.cutA.x, y: Dis.cutA.y), b = Dis.cutB
    let head = lerpPt(a, b, E.expoOut(p)), tail = lerpPt(a, b, E.expoIn(p))
    if p < 1 { ctx.fill(capsule(tail, head, 20), K.coral) }
  }

  /// The blue frame (with VM on it) torn along the cut, the halves flying apart.
  func split(_ ctx: GraphicsContext, _ c: Cam) {
    let d = CGFloat(1500 * E.expoIn(prog(t, Dis.splitAt, 0.44)))
    let n = CGPoint(x: 0.8829, y: 0.4695)       // toward the bottom right
    for side in [-1.0, 1.0] {
      var p = ctx
      let s = CGFloat(side)
      p.translateBy(x: n.x * d * s, y: n.y * d * s)
      p.rotate(deg: Double(10 * s) * E.expoIn(prog(t, Dis.splitAt, 0.44)), about: CGPoint(x: 960, y: 540))
      p.clip(to: side > 0 ? halfPlane(Dis.cutA, Dis.cutB) : halfPlane(Dis.cutB, Dis.cutA))
      p.field(.bluePop)
      var w = p
      w.camera(c)
      vm(w)
      // a coral edge along the tear, fading
      let o = 1 - prog(t, Dis.splitAt, 0.3)
      if o > 0 {
        var e = p
        e.opacity = o
        e.stroke(Path { q in q.move(to: Dis.cutA); q.addLine(to: Dis.cutB) }, K.coral, 10)
      }
    }
  }

  // MARK: the card

  /// Reel position (in items) for a value that spins and clacks onto its final item at `lock`.
  func reel(_ lock: Double, final: Int, speed: Double = 13) -> Double {
    let D = 0.28
    let v = speed
    if t < lock - D { return Double(final) - v * D / 2 - v * (lock - D - t) }
    if t < lock { let u = (t - (lock - D)) / D; return Double(final) - v * D / 2 * (1 - u) * (1 - u) }
    // clack: overshoot by 12 px and bounce back
    let bounce = 12 / Dis.itemH
    return Double(final) + Double(bounce) * exp(-11 * (t - lock)) * sin(2 * .pi * 5 * (t - lock)) / 0.62
  }

  /// Which identity the card shows at t (it changes when a flip is edge-on).
  func identity() -> Int {
    var k = 0
    for (i, ft) in Dis.flips.enumerated() where t >= ft { k = i + 1 }
    return k
  }

  /// The card's flip angle (degrees about Y; 0 or 180 at rest).
  func flipAngle() -> Double {
    var a = 0.0
    for (i, ft) in Dis.flips.enumerated() where t >= ft - 0.11 {
      let p = E.cubicInOut(prog(t, ft - 0.11, 0.22))
      a = Double(i) * 180 + 180 * p
    }
    return a
  }

  func card(_ ctx: GraphicsContext, _ cam: Cam) {
    // flight in from the bottom right, then settle; shrink into the caret at 8.12
    let s = spring(t - 4.8, f: 1.9, z: 0.72)
    var center = lerpPt(CGPoint(x: 1960, y: 1500), Dis.center, s)
    var rot = mix(9, -2, spring(t - 4.8, f: 1.6, z: 0.5)) + 2 * E.cubicInOut(prog(t, 5.6, 0.8))
    var scale: CGFloat = 1
    var shrink = 0.0
    if t >= 8.12 {
      shrink = E.expoIn(prog(t, 8.12, 0.18))
      let caret = caretRect(at: 8.3)
      center = lerpPt(Dis.center, CGPoint(x: caret.midX, y: caret.midY), shrink)
      rot = mix(rot, 0, shrink)
      scale = 1
    }
    let ang = flipAngle()
    let shown = identity()
    let local = ang.truncatingRemainder(dividingBy: 360)
    let back = local > 90 && local < 270
    let deg = back ? local - 180 : (local >= 270 ? local - 360 : local)
    // world transform for card-local points
    let cr = cos(rot * .pi / 180), sr = sin(rot * .pi / 180)
    let w = mix(Double(Dis.cardW), 44, shrink), h = mix(Double(Dis.cardH), 66, shrink)
    let kx = CGFloat(w) / Dis.cardW, ky = CGFloat(h) / Dis.cardH
    let flip = flipY(ax: 0, ay: 0, deg: deg, d: 2600)
    func map(_ p: CGPoint) -> CGPoint {
      let q = flip(CGPoint(x: p.x * kx * scale, y: p.y * ky * scale))
      return CGPoint(x: center.x + q.x * cr - q.y * sr, y: center.y + q.x * sr + q.y * cr)
    }
    let body = Path(roundedRect: CGRect(x: -Dis.cardW / 2, y: -Dis.cardH / 2, width: Dis.cardW, height: Dis.cardH), cornerRadius: CGFloat(mix(34, 6, shrink)) / max(0.05, kx), style: .continuous)
      .subdivided(maxLength: 40).mapped(map)
    // shadow, body
    var sh = ctx
    sh.addFilter(.shadow(color: .black.opacity(0.22 * (1 - shrink)), radius: 34, x: 0, y: 26))
    sh.fill(body, shrink > 0.5 ? K.paper : K.white.opacity(0.9))
    if shrink > 0.35 { return }
    var c = ctx
    c.opacity = 1 - shrink / 0.35
    c.clip(to: body)
    // rows
    let ink = K.ink, keyCol = K.ink.opacity(0.42)
    let keys = ["MAKER", "MODEL", "SERIAL"]
    for r in 0..<3 {
      let y = Dis.rowsY[r]
      let kp = textPath(keys[r], .mono(500), size: 21, at: CGPoint(x: Dis.keyX, y: y + 8), anchor: .left, tracking: 0.22)
      c.fill(kp.subdivided(maxLength: 12).mapped(map), keyCol)
      if r < 2 {
        let dv = Path(CGRect(x: Dis.keyX, y: y + 97, width: Dis.cardW - 2 * 74, height: 2)).subdivided(maxLength: 60).mapped(map)
        c.fill(dv, K.ink.opacity(0.08))
      }
    }
    // values: reels until the flips, then whichever identity is up
    let base = Dis.valueSize * 0.705 / 2
    for r in 0..<2 {
      let y = Dis.rowsY[r]
      let lock = r == 0 ? 5.5 : 6.0
      var cc = c
      let win = Path(CGRect(x: Dis.valueX - 12, y: y - 72, width: Dis.cardW / 2 - Dis.valueX + 12 - 30, height: 144)).subdivided(maxLength: 60).mapped(map)
      cc.clip(to: win)
      if shown == 0 && t < lock + 0.6 {
        let final = 24
        let pos = reel(lock, final: final)
        let i0 = Int(pos.rounded(.down))
        let blur = t < lock ? CGFloat(min(26, 13 * Dis.itemH / 120 * 1.2)) * CGFloat(1 - E.cubicIn(prog(t, lock - 0.28, 0.28))) : 0
        for k in (i0 - 1)...(i0 + 2) {
          let off = CGFloat(Double(k) - pos) * Dis.itemH
          let s = k == final ? (r == 0 ? Dis.makers[0] : Dis.models[0]) : Dis.junk[abs(k * 7 + r * 3) % Dis.junk.count]
          let p = textPath(s, .compressed(900), size: Dis.valueSize, at: CGPoint(x: Dis.valueX, y: y + base + off), anchor: .left)
          let mp = p.subdivided(maxLength: 30).mapped(map)
          if blur > 1 {
            cc.smear(dx: 0, dy: blur, n: 5) { $0.fill(mp, ink) }
          } else {
            cc.fill(mp, ink)
          }
        }
      } else {
        let s = r == 0 ? Dis.makers[shown] : Dis.models[shown]
        let p = textPath(s, .compressed(900), size: Dis.valueSize, at: CGPoint(x: Dis.valueX, y: y + base), anchor: .left)
        cc.fill(p.subdivided(maxLength: 30).mapped(map), ink)
      }
      // the coral underline zips in under the maker as it locks
      if r == 0 {
        let z = E.expoOut(prog(t, 5.5, 0.16))
        let wv = textWidth(Dis.makers[shown], .compressed(900), size: Dis.valueSize)
        if z > 0 {
          let ul = Path(CGRect(x: Dis.valueX, y: y + base + 18, width: wv * CGFloat(z), height: 10)).subdivided(maxLength: 40).mapped(map)
          c.fill(ul, K.coral)
        }
      }
    }
    // the serial: characters shuffle, then lock left to right every 1/24 s, the last on 6.5
    let serial = Dis.serials[shown]
    let y = Dis.rowsY[2]
    let chars = Array(serial)
    let pool = Array("ABCDEFGHJKLMNPQRSTUVWXYZ0123456789")
    let tick = Int((t * 30).rounded(.down))
    let monoSize: CGFloat = 118
    let cw = monoSize * 0.6
    for (i, ch) in chars.enumerated() {
      let lock = 6.5 - Double(chars.count - 1 - i) / 24
      var shownCh = ch
      if shown == 0 && t < lock { shownCh = t < 6.0 ? (hash01(i, tick / 2, 3) < 0.5 ? "0" : "-") : pool[Int(hash01(i, tick, 11) * Double(pool.count))] }
      var pop: CGFloat = 1
      if shown == 0 && i == chars.count - 1 { pop = 1 + 0.25 * CGFloat(hit(t, 6.5, attack: 0.02, decay: 10)) }
      else if shown == 0 { pop = 1 + 0.12 * CGFloat(hit(t, lock, attack: 0.01, decay: 16)) }
      let x = Dis.valueX + CGFloat(i) * cw + cw / 2
      let p = textPath(String(shownCh), .mono(760), size: monoSize, at: CGPoint(x: 0, y: monoSize * 0.705 / 2), anchor: .center)
        .applying(CGAffineTransform(scaleX: pop, y: pop))
        .applying(CGAffineTransform(translationX: x, y: y))
      c.fill(p.subdivided(maxLength: 20).mapped(map), (shown == 0 && t < lock) ? ink.opacity(0.35) : ink)
    }
  }

  // MARK: the terminal

  func caretRect(at tt: Double) -> CGRect {
    let typed = typedCount(tt)
    let line = tt >= Dis.returnAt ? 1 : 0
    let x = Dis.lineX + CGFloat(line == 1 ? 0 : typed) * Dis.charW
    let y = Dis.lineY + CGFloat(line) * 110
    return CGRect(x: x + 3, y: y - Dis.mono * 0.76, width: Dis.charW - 6, height: Dis.mono * 0.98)
  }

  func typedCount(_ tt: Double) -> Int {
    if tt < Dis.typeAt { return 2 }
    return min(Dis.command.count, 2 + Int(((tt - Dis.typeAt) * Dis.cps).rounded(.down)))
  }

  func terminal(_ ctx: GraphicsContext) {
    var c = ctx
    // the line flies up and out as the answer erupts
    let out = E.expoIn(prog(t, Dis.eruptAt, 0.22))
    c.translateBy(x: 0, y: CGFloat(-700 * out))
    if out >= 1 { return }
    let n = typedCount(t)
    let jolt = t >= Dis.returnAt ? CGFloat(-4 * hit(t, Dis.returnAt, attack: 0.01, decay: 14)) : 0
    let s = String(Dis.command.prefix(n))
    if t >= 8.3 {
      let prompt = textPath("$", .mono(600), size: Dis.mono, at: CGPoint(x: Dis.lineX, y: Dis.lineY + jolt), anchor: .left)
      c.fill(prompt, K.coral)
      if n > 2 {
        let rest = String(s.dropFirst(2))
        let p = textPath(rest, .mono(500), size: Dis.mono, at: CGPoint(x: Dis.lineX + 2 * Dis.charW, y: Dis.lineY + jolt), anchor: .left)
        c.fill(p, K.paper)
      }
    }
    // the paper flash running along the line on Return
    if t >= Dis.returnAt && t < Dis.returnAt + 0.25 {
      let p = prog(t, Dis.returnAt, 0.18)
      let x0 = Dis.lineX, x1 = Dis.lineX + CGFloat(Dis.command.count) * Dis.charW
      let hx = x0 + (x1 - x0) * CGFloat(E.expoOut(p))
      var f = c
      f.opacity = 1 - prog(t, Dis.returnAt + 0.1, 0.15)
      f.fill(Path(CGRect(x: x0, y: Dis.lineY + 16, width: hx - x0, height: 4)), K.paper)
    }
    // the caret (the card became it): solid while typing, blinking once idle
    if t >= 8.3 {
      let r = caretRect(at: t)
      var on = true
      if t > 8.8 && t < Dis.returnAt { on = (t - 8.8).truncatingRemainder(dividingBy: 0.25) < 0.14 }
      if t >= Dis.returnAt { on = (t - Dis.returnAt).truncatingRemainder(dividingBy: 0.25) < 0.15 }
      if on { c.fill(Path(roundedRect: r, cornerRadius: 4), K.paper) }
    }
  }

  // MARK: none

  func noneLetter(_ i: Int) -> LetterXf {
    var l = LetterXf()
    let e = prog(t, Dis.eruptAt + 0.015 * Double(i), 0.18)
    // arrive skewed by their own speed, spring upright
    let up = spring(t - Dis.eruptAt - 0.12 - 0.02 * Double(i), f: 2.6, z: 0.5)
    l.skew = 20 * (1 - up) * (i % 2 == 0 ? 1 : 0.8)
    l.sx = CGFloat(1 + 0.14 * (1 - up))
    l.sy = CGFloat(1 - 0.1 * (1 - up))
    _ = e
    // from 10.0 the o makes room for the disc; n n e bob on eighths and lean away
    if t >= 10.0 {
      let room = spring(t - 10.0, f: 2.2, z: 0.6)
      let side: CGFloat = i == 0 ? -1 : 1
      if i != 1 { l.dx = side * 64 * CGFloat(room) }
      let bob = abs(sin(Double.pi * (t - 10.0) / eighth))
      if i != 1 { l.dy = CGFloat(-22 * bob) * (t < 10.5 ? 1 : 0) }
      if i != 1 { l.rot = Double(side) * (4 + 5 * bob) * room }
      l.pivotY = 1
    }
    // from 10.5 they fall away, staggered
    if t >= 10.5 && i != 1 {
      let order = i == 0 ? 0.0 : (i == 2 ? 0.04 : 0.08)
      let u = max(0, t - 10.5 - order)
      l.dy += CGFloat(0.5 * 7000 * u * u)
      l.rot += (i == 0 ? -1 : 1) * 260 * u * u * 3
      l.dx += CGFloat((i == 0 ? -1 : 1) * 180 * u)
    }
    if i == 1 && t >= 10.0 { l.hidden = true }
    return l
  }

  func answer(_ ctx: GraphicsContext) {
    let w = Words.get("none", .compressed(900))
    let p = E.expoOut(prog(t, Dis.eruptAt, 0.18))
    // grows from the caret's next line to fill the frame
    let fromSize = Dis.mono
    let size = CGFloat(mix(Double(fromSize), Double(Dis.noneSize), p))
    let from = CGPoint(x: Dis.lineX + w.width * fromSize / Fonts.refSize / 2, y: Dis.lineY + 110)
    let to = CGPoint(x: 960, y: Dis.noneBaseline)
    let at = lerpPt(from, to, p)
    let col = t < 10.0 ? K.coral : K.ink
    ctx.word(w, size: size, at: at, color: col) { i, _ in noneLetter(i) }
    if t >= 10.0 { disc(ctx, w, at: at, size: size) }
  }

  /// The o of none as a disc with orbiting dots; it drifts to the centre and grows to swallow
  /// the frame by 11.0.
  func disc(_ ctx: GraphicsContext, _ w: Word, at: CGPoint, size: CGFloat) {
    let oc = GraphicsContext.letterCenter(w, 1, size: size, at: at)
    let ob = w.glyphs[1].bounds
    let k = size / Fonts.refSize
    let morph = E.expoOut(prog(t, 10.0, 0.14))
    let r0 = CGFloat(ob.height * k / 2)
    var R = CGFloat(mix(Double(r0), Double(r0) * 1.06, morph))
    let grow = spring(t - 10.5, f: 1.8, z: 0.7)
    R *= CGFloat(1 + 0.6 * grow)
    let swallow = E.expoIn(prog(t, 10.7, 0.3))
    R = CGFloat(mix(Double(R), 1350, swallow))
    let c = lerpPt(oc, CGPoint(x: 960, y: 540), spring(t - 10.45, f: 1.6, z: 0.75))
    // the outline goes from the o's own shape to the circle
    if morph < 1 {
      let g = w.glyphs[1]
      let contours = flatten(g.path, tolerance: 1)
      if let outer = contours.max(by: { abs(signedArea($0)) < abs(signedArea($1)) }) {
        let pts = outer.map { CGPoint(x: oc.x + ($0.x - ob.midX) * k, y: oc.y + ($0.y - ob.midY) * k) }
        let circ = (0..<200).map { i -> CGPoint in
          let a = Double(i) / 200 * 2 * .pi
          return CGPoint(x: c.x + R * CGFloat(cos(a)), y: c.y + R * CGFloat(sin(a)))
        }
        let m = Morph(pts, circ, n: 200)
        ctx.fill(m.path(morph), K.ink)
      }
    } else {
      ctx.fill(circle(c, R), K.ink)
    }
    // rim
    var rim = ctx
    rim.opacity = 0.9 * (1 - swallow)
    rim.stroke(circle(c, R - 16), K.paper, 4)
    // the dots orbit, faster and faster, smearing into rings
    let u = max(0, t - 10.0)
    let cols = [K.blue, K.purple, K.pink, K.paper]
    let radii: [CGFloat] = [0.26, 0.44, 0.6, 0.76]
    let sizes: [CGFloat] = [0.1, 0.085, 0.075, 0.065]
    let phases = [0.3, 2.2, 4.0, 5.3]
    let appear = E.backOut(prog(t, 10.02, 0.2))
    var d = ctx
    d.opacity = 1 - swallow
    for i in 0..<4 {
      let speed = 2 * Double.pi * (0.6 + 1.6 * u + 2.4 * u * u) * (i % 2 == 0 ? 1 : -1.15)
      let ang = phases[i] + (i % 2 == 0 ? 1 : -1.15) * 2 * .pi * (0.6 * u + 0.8 * u * u + 0.8 * u * u * u)
      let rr = R * radii[i] * CGFloat(appear)
      let ds = R * sizes[i] * CGFloat(appear)
      let trail = min(2 * Double.pi * 0.95, abs(speed) * 0.05)
      if trail > 0.15 {
        var arc = Path()
        let dirn = speed > 0 ? -1.0 : 1.0
        arc.addArc(center: c, radius: rr, startAngle: .radians(ang + dirn * trail), endAngle: .radians(ang), clockwise: dirn < 0)
        var a = d
        a.opacity = (1 - swallow) * 0.55
        a.stroke(arc, cols[i], ds * 1.6)
      }
      d.fill(circle(CGPoint(x: c.x + rr * CGFloat(cos(ang)), y: c.y + rr * CGFloat(sin(ang))), ds), cols[i])
    }
    d.fill(circle(c, R * 0.07 * CGFloat(appear)), K.paper)
  }
}

extension Disguise {
  static func fieldAt(_ t: Double, _ p: CGPoint) -> Field {
    if t >= 10.75 { return t > 10.95 ? .ink : .coral }
    return Dis.field(t)
  }
}

/// A line of text as one path (baseline at at.y).
func textPath(_ s: String, _ face: TF, size: CGFloat, at: CGPoint, anchor: WordAnchor = .left, tracking: CGFloat = 0) -> Path {
  wordPath(Words.get(s, face, tracking: tracking), size: size, at: at, anchor: anchor)
}

func textWidth(_ s: String, _ face: TF, size: CGFloat, tracking: CGFloat = 0) -> CGFloat {
  Words.get(s, face, tracking: tracking).width * size / Fonts.refSize
}
