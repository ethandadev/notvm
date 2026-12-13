import SwiftUI

// 02 / TWO WORLDS (11 to 17 s). The disc splits and drags the frame open: coral on the left, blue
// on the right. LINUX and WINDOWS drift apart; their I and N trade places across the seam; the
// fields swap; every letter melts into a strip and the strips become two windows. The Windows one
// flies forward until it is the whole frame: a file drops in, the clipboard pours into a note,
// ⌘ and ⇥ thump down and switch windows, the Mac's menu bar slides away. Then the camera pulls
// back: the desktop was a laptop's screen all along.

enum TW {
  static let linuxSize: CGFloat = 290
  static let winSize: CGFloat = 212
  static let baseline: CGFloat = 540 + 0.705 * 290 / 2
  static let winBaseline: CGFloat = 540 + 0.705 * 212 / 2
  static let drift = 60.0
  static let swapAt = 11.5
  static let swapDur = 0.42
  static let morphAt = 12.5
  static let flyAt = 13.0
  static let flyDur = 0.46
  static let pullAt = 16.0

  // the two floating windows (content rect centre and scale of a 1940x1229 desktop)
  static let winC = CGPoint(x: 1340, y: 548), winS: CGFloat = 0.42
  static let linC = CGPoint(x: 560, y: 540), linS: CGFloat = 0.36
  static let titleH: CGFloat = 60

  /// The full-frame desktop: 1940x1229 with its bottom on the frame's bottom (the laptop's
  /// screen at the full pose lines up with it exactly).
  static let fullC = CGPoint(x: 960, y: 1080 - 1229.0 / 2)

  static func linuxX(_ t: Double) -> CGFloat { 470 - CGFloat(drift * (t - 11.0)) }
  static func winX(_ t: Double) -> CGFloat { 1450 + CGFloat(drift * (t - 11.0)) }

  /// The laptop pose while the camera pulls back (16 to 17) and turns on the turntable after.
  static let fullPose: Pose = {
    let zoom = 2.218
    let s = zoom * 900 / Mac.L
    let cy = 1080 + (Mac.T / 2 + (Mac.H - Mac.screenY - Mac.screenH)) * s
    return Pose(lid: 0, pitch: 0, yaw: 0, zoom: zoom, cx: 960, cy: cy, persp: 6000)
  }()
  static let threeQuarter = Pose(lid: 20, pitch: -14, yaw: -22, zoom: 0.6, cx: 960, cy: 700, persp: 2600)
}

/// Geometric zoom blend between poses (a push feels like constant speed).
func zoomBlend(_ a: Pose, _ b: Pose, _ f: Double) -> Pose {
  var p = Pose.blend(a, b, f)
  p.zoom = a.zoom * pow(b.zoom / a.zoom, f)
  p.persp = a.persp * pow(b.persp / a.persp, f)
  return p
}

struct TwoWorlds: View {
  let t: Double

  var body: some View {
    if t < TW.pullAt {
      Canvas { ctx, _ in draw(ctx) }
        .frame(width: 1920, height: 1080)
    } else {
      PullBack(t: t)
    }
  }

  func cam() -> Cam {
    var c = baseCam(t)
    if t >= 13.4 {
      // on the desktop the drift is gentle and the frame never shows an edge
      let k = 1 - E.cubicInOut(prog(t, 15.7, 0.3))
      c.x *= 0.5 * CGFloat(k); c.y *= 0.5 * CGFloat(k)
      c.rot = (0.5 * sin(2 * .pi * 0.21 * (t - 13.4)) + c.rot * 0.2) * k
      c.zoom = 1 + (c.zoom - 1) * 0.5 * CGFloat(k)
      // a 4 px dip on each key press
      c.y += CGFloat(4 * (hit(t, 14.5, attack: 0.02, decay: 10) + hit(t, 14.75, attack: 0.02, decay: 10)))
    }
    return c
  }

  // MARK: regions

  /// The seam's tilt (degrees from vertical) and whether the fields have swapped.
  func seam() -> (Double, Bool) {
    let swapped = t >= 12.0
    if t < 11.9 { return (0, false) }
    if t < 12.0 { return (30 * E.expoIn(prog(t, 11.9, 0.1)), false) }
    return (30 * exp(-7 * (t - 12.0)) * cos(2 * .pi * 2.2 * (t - 12.0)), swapped)
  }

  func regions() -> (left: Path, right: Path, leftField: Field, rightField: Field) {
    let (tilt, swapped) = seam()
    let a = tilt * .pi / 180
    let dx = CGFloat(sin(a)) * 2000, dy = CGFloat(cos(a)) * 2000
    let top = CGPoint(x: 960 + dx, y: 540 - dy), bottom = CGPoint(x: 960 - dx, y: 540 + dy)
    let left = halfPlane(top, bottom), right = halfPlane(bottom, top)
    return (left, right, swapped ? .blue : .coral, swapped ? .coral : .blue)
  }

  func draw(_ ctx0: GraphicsContext) {
    if t >= 13.0 + TW.flyDur - 0.02 { desktop(ctx0); return }
    let c = cam()
    let r = regions()
    // fields, each clipped to its side of the seam
    for (path, f) in [(r.left, r.leftField), (r.right, r.rightField)] {
      var cc = ctx0
      cc.clip(to: path)
      cc.field(f, breathe: 0.5 + 0.5 * sin(2 * .pi * t))
    }
    // the hairline seam
    let (tilt, _) = seam()
    let a = tilt * .pi / 180
    var sl = Path()
    sl.move(to: CGPoint(x: 960 + CGFloat(sin(a)) * 1400, y: 540 - CGFloat(cos(a)) * 1400))
    sl.addLine(to: CGPoint(x: 960 - CGFloat(sin(a)) * 1400, y: 540 + CGFloat(cos(a)) * 1400))
    var w = ctx0
    w.camera(c)
    if t < TW.morphAt {
      words(w, r)
    } else {
      morphs(w, c)
    }
    if t < 12.9 { ctx0.stroke(sl, Color.white.opacity(0.9), 3) }
    // the doors: the swallowed disc split in half, sliding apart
    if t < 11.45 {
      let d = CGFloat(1400 * E.quartOut(prog(t, 11.0, 0.42)))
      ctx0.fill(Path(CGRect(x: -400 - d, y: -200, width: 1360, height: 1480)), K.ink)
      ctx0.fill(Path(CGRect(x: 960 + d, y: -200, width: 1360, height: 1480)), K.ink)
    }
  }

  // MARK: LINUX / WINDOWS

  /// Text drawn twice: ink where the field is coral, paper where it is blue.
  func twoTone(_ ctx: GraphicsContext, _ r: (left: Path, right: Path, leftField: Field, rightField: Field), _ body: (GraphicsContext, Color) -> Void) {
    for (path, f) in [(r.left, r.leftField), (r.right, r.rightField)] {
      var cc = ctx
      cc.clip(to: path)
      _ = f; body(cc, K.ink)
    }
  }

  func flying() -> [(from: (Bool, Int), to: (Bool, Int))] {
    // (word is LINUX?, letter index): I and N of each word trade places
    [((true, 1), (false, 1)), ((true, 2), (false, 2)), ((false, 1), (true, 1)), ((false, 2), (true, 2))]
  }

  func words(_ ctx: GraphicsContext, _ r: (left: Path, right: Path, leftField: Field, rightField: Field)) {
    let lw = Words.get("LINUX", .compressed(900)), ww = Words.get("WINDOWS", .compressed(900))
    let lo = CGPoint(x: TW.linuxX(t), y: TW.baseline), wo = CGPoint(x: TW.winX(t), y: TW.winBaseline)
    let swapping = t >= TW.swapAt && t < TW.swapAt + TW.swapDur
    // the words, minus the letters in flight; the landing squashes the new letters
    twoTone(ctx, r) { c, col in
      c.word(lw, size: TW.linuxSize, at: lo, color: col) { i, _ in
        var l = LetterXf()
        if swapping && (i == 1 || i == 2) { l.hidden = true }
        let (sx, sy) = landing(t, TW.swapAt + TW.swapDur, amount: 0.14)
        if i == 1 || i == 2 { l.sx = sx; l.sy = sy; l.pivotY = 1 }
        l.dy = CGFloat(-8 * kickEnv(t)) * CGFloat(i % 2 == 0 ? 1 : 0.5)
        return l
      }
      c.word(ww, size: TW.winSize, at: wo, color: col) { i, _ in
        var l = LetterXf()
        if swapping && (i == 1 || i == 2) { l.hidden = true }
        let (sx, sy) = landing(t, TW.swapAt + TW.swapDur, amount: 0.14)
        if i == 1 || i == 2 { l.sx = sx; l.sy = sy; l.pivotY = 1 }
        l.dy = CGFloat(-8 * kickEnv(t)) * CGFloat(i % 2 == 1 ? 1 : 0.5)
        return l
      }
    }
    guard swapping else { return }
    // the letters in flight, on crossing arcs, changing colour as they cross the seam
    let p = E.cubicInOut(prog(t, TW.swapAt, TW.swapDur))
    for (k, f) in flying().enumerated() {
      let (fromL, fi) = f.from, (toL, ti) = f.to
      let fromW = fromL ? lw : ww, toW = toL ? lw : ww
      let fromS = fromL ? TW.linuxSize : TW.winSize, toS = toL ? TW.linuxSize : TW.winSize
      let a = GraphicsContext.letterCenter(fromW, fi, size: fromS, at: fromL ? lo : wo)
      let b = GraphicsContext.letterCenter(toW, ti, size: toS, at: toL ? lo : wo)
      let up: CGFloat = fromL ? -1 : 1
      let lift: CGFloat = (k % 2 == 0 ? 260 : 190) * up
      let ctrl = CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 + lift * 1.6)
      let q = bez2(a, ctrl, b, p)
      let size = CGFloat(mix(Double(fromS), Double(toS), p))
      let g = fromW.glyphs[fi]
      let kk = size / Fonts.refSize
      let rot = (fromL ? 1.0 : -1.0) * 24 * sin(Double.pi * p)
      // lean along the direction of travel
      let q2 = bez2(a, ctrl, b, min(1, p + 0.02))
      let vx = Double(q2.x - q.x) * 60
      let lean = Lean.of(vx: vx * 0.9)
      twoTone(ctx, r) { c, col in
        var cc = c
        cc.translateBy(x: q.x, y: q.y)
        cc.rotate(by: .degrees(rot))
        cc.concatenate(CGAffineTransform(a: 1, b: 0, c: -tan(lean.skew * .pi / 180), d: 1, tx: 0, ty: 0))
        cc.scaleBy(x: kk * lean.sx, y: kk * lean.sy)
        cc.translateBy(x: -g.bounds.midX, y: -g.bounds.midY)
        cc.fill(g.path, col)
      }
    }
  }

  // MARK: letters into windows

  /// A window's frame rect (content plus title bar) at a content centre and scale.
  static func windowRect(_ c: CGPoint, _ s: CGFloat) -> CGRect {
    let w = 1940 * s, h = 1229 * s, th = TW.titleH * s
    return CGRect(x: c.x - w / 2, y: c.y - h / 2 - th, width: w, height: h + th)
  }

  func morphs(_ ctx: GraphicsContext, _ cam: Cam) {
    let r = regions()
    let lw = Words.get("LINUX", .compressed(900)), ww = Words.get("WINDOWS", .compressed(900))
    let lo = CGPoint(x: TW.linuxX(t), y: TW.baseline), wo = CGPoint(x: TW.winX(t), y: TW.winBaseline)
    let p = E.cubicInOut(prog(t, TW.morphAt, 0.36))
    let reveal = E.cubicInOut(prog(t, TW.morphAt + 0.3, 0.2))
    // the two windows float in from where the words were
    let fly = prog(t, TW.flyAt, TW.flyDur)
    for isLinux in [true, false] {
      let w = isLinux ? lw : ww
      let size = isLinux ? TW.linuxSize : TW.winSize
      let origin = isLinux ? lo : wo
      let rect = TwoWorlds.windowRect(isLinux ? TW.linC : TW.winC, isLinux ? TW.linS : TW.winS)
      let n = w.glyphs.count
      let k = size / Fonts.refSize
      let x0 = origin.x - w.width * k / 2
      let depth: CGFloat = isLinux ? 0.92 : 1.08
      var c = ctx
      c.concatenate(cam.affine(depth: depth).concatenating(cam.affine(depth: 1).inverted()))
      // after the morph the windows tilt and bob at their own depths
      let bob = CGFloat(8 * sin(2 * .pi * 0.9 * t + (isLinux ? 0 : 1.7)))
      let tiltDeg = (isLinux ? -4.0 : 3.0) * reveal
      if isLinux && fly > 0 {
        // the Linux window spins away past the left of the frame
        let e = E.expoIn(fly)
        c.translateBy(x: CGFloat(-1500 * e), y: CGFloat(-120 * e))
        c.rotate(deg: -50 * e, about: CGPoint(x: rect.midX, y: rect.midY))
      }
      if p < 1 || reveal < 1 {
        for i in 0..<n {
          let g = w.glyphs[i]
          let strip = CGRect(x: rect.minX + rect.width * CGFloat(i) / CGFloat(n), y: rect.minY, width: rect.width / CGFloat(n) + 0.5, height: rect.height)
          let contours = flatten(g.path, tolerance: 1.5)
          guard let outer = contours.max(by: { abs(signedArea($0)) < abs(signedArea($1)) }) else { continue }
          let pts = outer.map { CGPoint(x: x0 + (g.x + $0.x) * k, y: origin.y + $0.y * k) }
          let stripPoly = boxPolygon(Box(c: CGPoint(x: strip.midX, y: strip.midY + bob), w: strip.width, h: strip.height, r: CGFloat(10 * (1 - p)), rot: tiltDeg))
          let lp = E.cubicInOut(clamp01((p - 0.06 * Double(i) / Double(n)) / 0.94))
          var path = Morph(pts, stripPoly, n: 140).path(lp)
          // holes (D, O) close as the letter melts
          for hole in contours where hole != outer {
            let hp = hole.map { CGPoint(x: x0 + (g.x + $0.x) * k, y: origin.y + $0.y * k) }
            let cx = hp.reduce(0) { $0 + $1.x } / CGFloat(hp.count), cy = hp.reduce(0) { $0 + $1.y } / CGFloat(hp.count)
            let s = CGFloat(1 - lp)
            if s > 0.02 {
              var hpath = Path()
              for (j, q) in hp.enumerated() {
                let m = lerpPt(CGPoint(x: cx, y: cy), q, Double(s))
                if j == 0 { hpath.move(to: m) } else { hpath.addLine(to: m) }
              }
              hpath.closeSubpath()
              path.addPath(hpath)
            }
          }
          // colour: from the field's text colour toward the window's own
          let target: Field = .paper
          let startOnCoral = (isLinux ? r.leftField : r.rightField) == .coral
          _ = startOnCoral; let start: Field = .ink
          let col = mixColor(start, target, lp)
          c.fill(path, with: .color(col), style: FillStyle(eoFill: true))
        }
      }
      if reveal > 0 {
        var wc = c
        wc.opacity = reveal
        let center = isLinux ? TW.linC : TW.winC
        var pose = WinPose(c: CGPoint(x: center.x, y: center.y + bob), s: isLinux ? TW.linS : TW.winS, rot: tiltDeg, yrot: isLinux ? -18 * reveal : 25 * reveal, radius: 22)
        if !isLinux && fly > 0 {
          pose = WinPose.lerp(pose, WinPose(c: TW.fullC, s: 1, rot: 0, yrot: 0, radius: 0), fly)
        }
        drawWindow(wc, pose: pose, linux: isLinux)
      }
    }
  }

  // MARK: the desktop

  func desktop(_ ctx0: GraphicsContext) {
    var ctx = ctx0
    ctx.field(.paper)
    let c = cam()
    ctx.camera(c)
    // scaled a touch so the drift never shows an edge; exact again by 16.0
    let fit = 1 + 0.03 * (1 - E.cubicInOut(prog(t, 15.7, 0.3))) * E.cubicInOut(prog(t, 13.42, 0.4))
    ctx.scale(CGFloat(fit), CGFloat(fit), about: CGPoint(x: 960, y: 1080))
    drawWindow(ctx, pose: WinPose(c: TW.fullC, s: 1, rot: 0, yrot: 0, radius: 0), linux: false, chrome: false)
    DesktopFX(t: t).draw(ctx)
    // the Mac's menu bar along the top until immersive mode slides it away
    let up = E.expoIn(prog(t, 15.5, 0.22))
    if up < 1 {
      var m = ctx0
      m.translateBy(x: 0, y: CGFloat(-30 * up))
      m.fill(Path(CGRect(x: 0, y: 0, width: 1920, height: 28)), K.paper.opacity(0.82))
      var x: CGFloat = 26
      for wd in [44, 72, 50, 46, 58] {
        m.fill(Path(roundedRect: CGRect(x: x, y: 10, width: CGFloat(wd), height: 8), cornerRadius: 4), K.ink.opacity(0.55))
        x += CGFloat(wd) + 22
      }
      m.fill(circle(CGPoint(x: 1880, y: 14), 6), K.ink.opacity(0.5))
      m.fill(Path(roundedRect: CGRect(x: 1790, y: 10, width: 70, height: 8), cornerRadius: 4), K.ink.opacity(0.4))
    }
    // ⌘ and ⇥
    if t >= 14.3 && t < 15.9 { keycaps(ctx0) }
  }

  func keycaps(_ ctx: GraphicsContext) {
    let caps = ["\u{2318}", "\u{21E5}"]
    let downs = [14.5, 14.75]
    for i in 0..<2 {
      let rise = E.backOut(prog(t, 14.3 + 0.06 * Double(i), 0.2), 1.2)
      let drop = E.expoIn(prog(t, 15.5 + 0.05 * Double(i), 0.3))
      var press = hit(t, downs[i], attack: 0.03, decay: 9)
      if i == 1 { press = max(press, 0.6 * hit(t, 15.0, attack: 0.03, decay: 11), 0.6 * hit(t, 15.25, attack: 0.03, decay: 11)) }
      let x: CGFloat = i == 0 ? 818 : 1102
      let y = 820 + CGFloat(500 * (1 - rise)) + CGFloat(700 * drop)
      Keycap3D(label: caps[i], size: 240, press: press).draw(ctx, at: CGPoint(x: x, y: y))
    }
  }

  static func fieldAt(_ t: Double, _ p: CGPoint) -> Field {
    if t < 11.2 { return .ink }
    if t >= 12.95 { return t < 16.0 ? (p.y > 900 ? .paper : .blue) : .ink }
    let swapped = t >= 12.0
    let left = p.x < 960
    return left != swapped ? .blue : .coral
  }
}

// MARK: - Windows (a Mac window holding a guest's desktop)

/// The desktop textures, readable from Canvas drawing code.
enum Desk {
  nonisolated(unsafe) static var linux: CGImage?
  nonisolated(unsafe) static var windows: CGImage?
}

struct WinPose {
  var c: CGPoint        // content centre
  var s: CGFloat        // scale of the 1940x1229 content
  var rot: Double       // degrees
  var yrot: Double      // degrees about Y (faked with an affine)
  var radius: CGFloat

  static func lerp(_ a: WinPose, _ b: WinPose, _ f: Double) -> WinPose {
    let e = E.expoInOut(f)
    let s = a.s * pow(b.s / a.s, CGFloat(e))
    // the centre travels so the content's bottom-left glides into the frame's
    return WinPose(c: lerpPt(a.c, b.c, E.cubicInOut(f)), s: s, rot: mix(a.rot, b.rot, E.cubicInOut(f)), yrot: mix(a.yrot, b.yrot, E.cubicInOut(f)),
                   radius: CGFloat(mix(Double(a.radius), 0, E.quadIn(f))))
  }
}

func drawWindow(_ ctx: GraphicsContext, pose: WinPose, linux: Bool, chrome: Bool = true) {
  var c = ctx
  c.translateBy(x: pose.c.x, y: pose.c.y)
  c.rotate(by: .degrees(pose.rot))
  let yr = pose.yrot * .pi / 180
  c.concatenate(CGAffineTransform(a: CGFloat(cos(yr)), b: CGFloat(sin(yr) * 0.18), c: 0, d: 1, tx: 0, ty: 0))
  c.scaleBy(x: pose.s, y: pose.s)
  let w: CGFloat = 1940, h: CGFloat = 1229, th = TW.titleH
  let r = pose.radius / max(0.05, pose.s)
  let frame = CGRect(x: -w / 2, y: -h / 2 - (chrome ? th : 0), width: w, height: h + (chrome ? th : 0))
  let shape = Path(roundedRect: frame, cornerRadius: r, style: .continuous)
  if chrome {
    var sh = c
    sh.addFilter(.shadow(color: .black.opacity(0.35), radius: 40, x: 0, y: 30))
    sh.fill(shape, linux ? Color(red: 0.16, green: 0.16, blue: 0.18) : Color(red: 0.91, green: 0.91, blue: 0.93))
  }
  var cc = c
  cc.clip(to: shape)
  if let img = linux ? Desk.linux : Desk.windows {
    cc.draw(Image(decorative: img, scale: 2), in: CGRect(x: -w / 2, y: -h / 2, width: w, height: h))
  }
  if chrome {
    let ty = -h / 2 - th / 2
    for (i, col) in [Color(red: 1, green: 0.37, blue: 0.34), Color(red: 1, green: 0.74, blue: 0.18), Color(red: 0.16, green: 0.78, blue: 0.25)].enumerated() {
      c.fill(circle(CGPoint(x: -w / 2 + 40 + CGFloat(i) * 36, y: ty), 11), col)
    }
    c.fill(Path(roundedRect: CGRect(x: -90, y: ty - 7, width: 180, height: 14), cornerRadius: 7), (linux ? K.paper : K.ink).opacity(0.25))
  }
}

// MARK: - The desktop's little events

struct DesktopFX {
  let t: Double

  // the Documents folder in Explorer's quick access, in desktop coordinates
  static let folder = CGPoint(x: 70, y: 392)

  /// Desktop coordinates to frame coordinates at the full pose.
  func f(_ p: CGPoint) -> CGPoint { CGPoint(x: p.x - 10, y: p.y - (1229 - 1080)) }

  func draw(_ ctx: GraphicsContext) {
    // the Start button pulses on the beat
    let start = f(CGPoint(x: 630, y: 1229 - 37))
    let k = 1 + 0.18 * kickEnv(t)
    var sc = ctx
    sc.translateBy(x: start.x, y: start.y)
    sc.scaleBy(x: CGFloat(k), y: CGFloat(k))
    let q: CGFloat = 15.5, gap: CGFloat = 2
    for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
      sc.fill(Path(roundedRect: CGRect(x: dx < 0 ? -q - gap / 2 : gap / 2, y: dy < 0 ? -q - gap / 2 : gap / 2, width: q, height: q), cornerRadius: 2), Color(red: 0.12, green: 0.5, blue: 0.95))
    }
    // a file dropped in from the Mac arcs into Documents, which bounces and glows
    let fp = f(DesktopFX.folder)
    if t >= 13.45 && t < 13.95 {
      let p = E.cubicInOut(prog(t, 13.45, 0.36))
      let a = CGPoint(x: -120, y: -260), ctrl = CGPoint(x: 700, y: -120)
      let q = bez2(a, ctrl, fp, p)
      let s = CGFloat(mix(1.6, 0.35, E.cubicIn(p)))
      let rot = mix(-30, 0, p)
      var dc = ctx
      dc.translateBy(x: q.x, y: q.y)
      dc.rotate(by: .degrees(rot))
      dc.scaleBy(x: s, y: s)
      docIcon(dc)
    }
    let land = 13.81
    if t >= land - 0.05 {
      let (sx, sy) = landing(t, land, amount: 0.25, f: 5, decay: 7)
      let glow = hit(t, land, attack: 0.03, decay: 3)
      var g = ctx
      g.opacity = glow
      g.fill(circle(fp, 70 + 40 * CGFloat(1 - glow)), K.blue.opacity(0.35))
      var fc = ctx
      fc.translateBy(x: fp.x, y: fp.y + 22)
      fc.scaleBy(x: sx * 1.0, y: sy)
      fc.translateBy(x: 0, y: -4)
      docIcon(fc)
      fc.fill(Path(roundedRect: CGRect(x: -34, y: 54, width: 68, height: 10), cornerRadius: 5), K.white.opacity(0.9))
      if glow > 0.01 { var gl = fc; gl.opacity = glow; gl.stroke(Path(roundedRect: CGRect(x: -44, y: -54, width: 88, height: 112), cornerRadius: 14), K.blue, 4) }
    }
    // the clipboard pours into a note that springs open
    if t >= 13.9 && t < 15.6 {
      let open = spring(t - 13.9, f: 2.6, z: 0.62)
      let close = E.expoIn(prog(t, 15.35, 0.22))
      let s = CGFloat(open) * CGFloat(1 - close)
      let nc = CGPoint(x: 1530, y: 690)
      var n = ctx
      n.translateBy(x: nc.x, y: nc.y + CGFloat(300 * close))
      n.scaleBy(x: s, y: s)
      var shc = n
      shc.addFilter(.shadow(color: .black.opacity(0.3), radius: 24, x: 0, y: 16))
      shc.fill(Path(roundedRect: CGRect(x: -260, y: -170, width: 520, height: 340), cornerRadius: 14), K.white)
      n.fill(Path(roundedRect: CGRect(x: -260, y: -170, width: 520, height: 46), cornerRadius: 14), Color(red: 0.93, green: 0.94, blue: 0.96))
      n.fill(Path(CGRect(x: -260, y: -140, width: 520, height: 16)), Color(red: 0.93, green: 0.94, blue: 0.96))
      n.fill(Path(roundedRect: CGRect(x: -236, y: -155, width: 110, height: 14), cornerRadius: 7), K.ink.opacity(0.3))
      // the bars pour in line by line, the caret chasing the last
      let lines: [CGFloat] = [420, 360, 440, 300, 380]
      let pour = prog(t, 14.2, 0.32)
      var caret = CGPoint(x: -230, y: -96)
      for (i, lw) in lines.enumerated() {
        let lp = clamp01(pour * Double(lines.count) - Double(i))
        if lp <= 0 { break }
        let y = -96 + CGFloat(i) * 46
        n.fill(Path(roundedRect: CGRect(x: -230, y: y, width: lw * CGFloat(E.cubicOut(lp)), height: 16), cornerRadius: 8), K.ink.opacity(0.22))
        caret = CGPoint(x: -230 + lw * CGFloat(E.cubicOut(lp)) + 10, y: y)
      }
      n.fill(Path(CGRect(x: caret.x, y: caret.y - 8, width: 3, height: 32)), K.blue.opacity((t * 4).truncatingRemainder(dividingBy: 1) < 0.6 ? 1 : 0))
    }
    if t >= 13.98 && t < 14.3 {
      let p = E.cubicInOut(prog(t, 13.98, 0.24))
      let a = CGPoint(x: -100, y: 760), ctrl = CGPoint(x: 700, y: 420), b = CGPoint(x: 1340, y: 640)
      let q = bez2(a, ctrl, b, p)
      var cc = ctx
      cc.translateBy(x: q.x, y: q.y)
      cc.rotate(by: .degrees(mix(-20, 10, p)))
      let s = CGFloat(1 - 0.6 * E.cubicIn(prog(t, 14.12, 0.12)))
      cc.scaleBy(x: s, y: s)
      chipIcon(cc)
    }
    // ⌘⇥ switches windows: the switcher panel
    if t >= 14.95 && t < 15.6 {
      let o = E.backOut(prog(t, 14.95, 0.16))
      let c2 = E.expoIn(prog(t, 15.45, 0.15))
      let s = CGFloat(o) * CGFloat(1 - c2)
      var sw = ctx
      sw.translateBy(x: 960, y: 420)
      sw.scaleBy(x: s, y: s)
      sw.fill(Path(roundedRect: CGRect(x: -420, y: -130, width: 840, height: 260), cornerRadius: 26), K.ink.opacity(0.78))
      let sel = t < 15.25 ? 1 : 2
      for i in 0..<3 {
        let x = CGFloat(i - 1) * 270
        let r = CGRect(x: x - 115, y: -85, width: 230, height: 150)
        if i == sel {
          sw.stroke(Path(roundedRect: r.insetBy(dx: -10, dy: -10), cornerRadius: 16), K.paper, 4)
        }
        sw.fill(Path(roundedRect: r, cornerRadius: 10), [K.blue, K.paper, K.coral][i].opacity(0.95))
        sw.fill(Path(roundedRect: CGRect(x: r.minX + 16, y: r.minY + 18, width: 120, height: 12), cornerRadius: 6), (i == 1 ? K.ink : K.paper).opacity(0.4))
        sw.fill(Path(roundedRect: CGRect(x: r.minX + 16, y: r.minY + 42, width: 180, height: 12), cornerRadius: 6), (i == 1 ? K.ink : K.paper).opacity(0.25))
      }
    }
  }

  func docIcon(_ c: GraphicsContext) {
    var p = Path()
    p.move(to: CGPoint(x: -34, y: -44)); p.addLine(to: CGPoint(x: 14, y: -44)); p.addLine(to: CGPoint(x: 34, y: -24))
    p.addLine(to: CGPoint(x: 34, y: 44)); p.addLine(to: CGPoint(x: -34, y: 44)); p.closeSubpath()
    var s = c
    s.addFilter(.shadow(color: .black.opacity(0.3), radius: 10, x: 0, y: 8))
    s.fill(p, K.white)
    var fold = Path()
    fold.move(to: CGPoint(x: 14, y: -44)); fold.addLine(to: CGPoint(x: 34, y: -24)); fold.addLine(to: CGPoint(x: 14, y: -24)); fold.closeSubpath()
    c.fill(fold, K.coral)
    for i in 0..<4 { c.fill(Path(roundedRect: CGRect(x: -22, y: -8 + CGFloat(i) * 12, width: i == 3 ? 26 : 44, height: 5), cornerRadius: 2.5), K.ink.opacity(0.25)) }
  }

  func folderIcon(_ c: GraphicsContext, glow: Double) {
    c.fill(Path(roundedRect: CGRect(x: -27, y: -44, width: 26, height: 16), cornerRadius: 4), Color(red: 0.88, green: 0.65, blue: 0.15))
    c.fill(Path(roundedRect: CGRect(x: -27, y: -36, width: 54, height: 36), cornerRadius: 4), Color(red: 0.95, green: 0.70, blue: 0.24))
    c.fill(Path(roundedRect: CGRect(x: -9, y: -22, width: 18, height: 13), cornerRadius: 2), Color(red: 0.35, green: 0.42, blue: 0.52))
    if glow > 0.01 {
      var g = c
      g.opacity = glow
      g.stroke(Path(roundedRect: CGRect(x: -31, y: -48, width: 62, height: 52), cornerRadius: 8), K.blue, 3)
    }
  }

  func chipIcon(_ c: GraphicsContext) {
    var s = c
    s.addFilter(.shadow(color: .black.opacity(0.3), radius: 12, x: 0, y: 8))
    s.fill(Path(roundedRect: CGRect(x: -70, y: -46, width: 140, height: 92), cornerRadius: 18), K.white)
    c.fill(Path(roundedRect: CGRect(x: -20, y: -56, width: 40, height: 20), cornerRadius: 6), K.blue)
    for i in 0..<3 { c.fill(Path(roundedRect: CGRect(x: -46, y: -16 + CGFloat(i) * 18, width: i == 2 ? 54 : 92, height: 8), cornerRadius: 4), K.ink.opacity(0.28)) }
  }
}

/// A big keycap seen a little from above: a dark skirt, a light top that sinks when pressed, a
/// contact shadow that tightens.
struct Keycap3D {
  let label: String
  let size: CGFloat
  let press: Double

  func draw(_ ctx: GraphicsContext, at p: CGPoint) {
    let depth = size * 0.11
    let sink = CGFloat(press) * depth * 0.8
    let (sx, sy) = (1 + 0.04 * CGFloat(press), 1 - 0.07 * CGFloat(press))
    var c = ctx
    c.translateBy(x: p.x, y: p.y)
    // contact shadow
    var sh = c
    sh.opacity = 0.35 + 0.25 * press
    sh.fill(Path(ellipseIn: CGRect(x: -size * 0.55, y: size * 0.42 + depth * 0.6, width: size * 1.1, height: size * 0.22)), K.black.opacity(0.6))
    sh.addFilter(.blur(radius: 18))
    c.scaleBy(x: sx, y: sy)
    let body = CGRect(x: -size / 2, y: -size / 2 + depth * 0.2, width: size, height: size)
    c.fill(Path(roundedRect: body.offsetBy(dx: 0, dy: depth), cornerRadius: size * 0.2, style: .continuous), Color(red: 0.70, green: 0.71, blue: 0.75))
    let top = body.offsetBy(dx: 0, dy: sink).insetBy(dx: size * 0.02, dy: size * 0.02)
    c.fill(Path(roundedRect: top, cornerRadius: size * 0.19, style: .continuous), Color(red: 0.985, green: 0.985, blue: 0.99))
    c.fill(Path(roundedRect: top.insetBy(dx: size * 0.06, dy: size * 0.06), cornerRadius: size * 0.15, style: .continuous), K.white)
    let w = Words.get(label, .pro(500))
    let k = size * 0.42
    c.word(w, size: k, at: CGPoint(x: 0, y: top.midY + k * 0.35), color: K.ink)
  }
}

// MARK: - The pull back to the laptop (16 to 17 s)

struct PullBack: View {
  let t: Double
  var body: some View {
    let f = E.expoInOut(prog(t, TW.pullAt, 1.0))
    var p = zoomBlend(TW.fullPose, TW.threeQuarter, f)
    p.yaw += -8 * (t - 17.0) * (t > 17.0 ? 1 : 0)
    let rig = Rig(p)
    var look = MacLook()
    look.glareAlpha = 0.14 * f
    look.screenRadius = Mac.screenW * 0.01 * CGFloat(f)
    look.shadowAlpha = f
    return ZStack(alignment: .topLeading) {
      Canvas { ctx, _ in ctx.field(.paper) }
      Laptop(rig: rig, look: look) { Tex(image: Assets.windows) }
        .transformEffect(baseCam(t).affine(depth: CGFloat(f)))
    }
    .frame(width: 1920, height: 1080)
  }
}
