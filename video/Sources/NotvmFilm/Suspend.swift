import SwiftUI

// 03 / SUSPEND (17 to 22.5 s). The laptop turns on the ink; its lid slams shut on the beat and the
// camera swings round to the front edge, where the closed machine is just two bars. On coral the
// bars stand up into a pause sign; time stops and the music drops out. On the hit the bars lie
// down into a progress bar that fills in exactly 0.40 s under a huge "0.4s"; the bar snaps back
// into the laptop, the lid springs open and the desktop is there. The lid drums on eighth notes,
// the laptop sinks, and the bar stretches into the timeline of the next chapter.

enum Sus {
  static let slam = 17.5            // the lid lands
  static let cut = 17.5             // the slam lands: hard cut to the bars on coral
  static let stand = 18.0           // bars stand up: pause
  static let slow = 18.75           // slow motion and silence
  static let hit = 19.0             // the bars lie flat; 0.4 s starts
  static let reform = 19.4          // the fill completes; the laptop re-forms
  static let sink = 21.0
  static let stretch = 21.5
  static let ticks = 22.0

  static let trackY: CGFloat = 800
  static let trackX0: CGFloat = 510, trackX1: CGFloat = 1410
  static let lineY: CGFloat = 720           // the timeline the next chapter runs on

  static let drum: [(Double, Bool)] = [(20.0, false), (20.25, true), (20.5, false), (20.625, true), (20.75, false), (20.875, true)]
  static let drumFields: [Field] = [.bluePop, .coral, .blue, .paper, .purple, .blue]

  static func field(_ t: Double) -> Field {
    if t < cut { return .paper }
    if t < hit { return .coral }
    if t < 20.0 { return .bluePop }
    if t < sink {
      var f = Field.bluePop
      for (i, d) in drum.enumerated() where t >= d.0 { f = drumFields[i] }
      return f
    }
    return .paper
  }

  /// The pause sign's two bars at rest.
  static let pauseL = Box(c: CGPoint(x: 960 - 118, y: 540), w: 440, h: 132, r: 30, rot: 90)
  static let pauseR = Box(c: CGPoint(x: 960 + 118, y: 540), w: 440, h: 132, r: 30, rot: -90)
  /// The bars the closed laptop becomes.
  static let barTop = Box(c: CGPoint(x: 960, y: 540 - 58), w: 860, h: 92, r: 46, rot: 0)
  static let barBottom = Box(c: CGPoint(x: 960, y: 540 + 58), w: 860, h: 92, r: 46, rot: 0)
}

struct Suspend: View {
  let t: Double

  var body: some View {
    ZStack(alignment: .topLeading) {
      Canvas { ctx, _ in back(ctx) }
      if let p = Suspend.pose(t) {
        Laptop(rig: Rig(p), look: look()) { Tex(image: Assets.windows) }
          .transformEffect(laptopXf(p))
      }
      Canvas { ctx, _ in front(ctx) }
    }
    .frame(width: 1920, height: 1080)
  }

  func cam() -> Cam {
    var c = baseCam(t)
    // slow motion: the drift nearly stops
    if t >= Sus.slow && t < Sus.hit {
      let k = 1 - 0.8 * E.cubicOut(prog(t, Sus.slow, 0.1))
      c.x *= CGFloat(k); c.y *= CGFloat(k); c.rot *= k
    }
    if t >= Sus.hit && t < Sus.reform {
      // a slow push through the fill
      c.zoom *= CGFloat(1 + 0.05 * E.sineOut(prog(t, Sus.hit, 0.4)))
    }
    return c
  }

  /// Camera plus the squash of each slam, about the laptop's base.
  func laptopXf(_ p: Pose) -> CGAffineTransform {
    var squash = 0.0
    squash = max(squash, hit(t, Sus.slam, attack: 0.01, decay: 18))
    for d in Sus.drum where !d.1 { squash = max(squash, hit(t, d.0, attack: 0.01, decay: 20)) }
    let base = CGPoint(x: p.cx, y: p.cy)
    let sq = CGAffineTransform(translationX: base.x, y: base.y)
      .scaledBy(x: CGFloat(1 + 0.012 * squash), y: CGFloat(1 - 0.03 * squash))
      .translatedBy(x: -base.x, y: -base.y)
    return sq.concatenating(cam().affine())
  }

  func look() -> MacLook {
    var l = MacLook()
    let closed = t >= Sus.slam - 0.02 && t < Sus.cut
    l.sleep = closed ? 0.6 + 0.4 * sin(2 * .pi * 2 * (t - Sus.slam)) : 0
    l.glareAlpha = 0.14
    return l
  }

  // MARK: the laptop's pose

  static let turn: Pose = TW.threeQuarter

  static func pose(_ t: Double) -> Pose? {
    if t < Sus.cut {
      var p = turn
      p.yaw = -22 - 8 * (t - 16.6)
      p.cy += 30 * (t - 17.0)
      // the slam: open (20) to shut (-90), landing on the beat
      let s = E.quadIn(prog(t, Sus.slam - 0.12, 0.12))
      p.lid = 20 - 110 * s
      if t >= Sus.slam { p.lid = -90 + 4 * exp(-30 * (t - Sus.slam)) * abs(sin(2 * .pi * 9 * (t - Sus.slam))) }
      return p
    }
    if t < Sus.reform { return nil }
    if t < Sus.sink + 0.45 {
      var closed = Pose(lid: -90, pitch: 0, yaw: 0, zoom: 1.0, cx: 960, cy: 0, persp: 2600)
      closed.cy = Suspend.cyFor(closed, edgeAt: Sus.trackY)
      let open = Pose(lid: 20, pitch: -12, yaw: 0, zoom: 0.62, cx: 960, cy: 890, persp: 2600)
      let f = E.cubicInOut(prog(t, Sus.reform, 0.4))
      var p = zoomBlend(closed, open, f)
      p.lid = -90 + 110 * spring(t - Sus.reform - 0.04, f: 2.6, z: 0.62)
      if t >= 20.0 - 0.08 { p.lid = drumLid(t) }
      // the turntable carries on gently through the drum
      p.yaw = 6 * sin(2 * .pi * 0.25 * (t - Sus.reform)) * f
      // sink away
      p.cy += 1000 * E.expoIn(prog(t, Sus.sink, 0.4))
      return p
    }
    return nil
  }

  static func drumLid(_ t: Double) -> Double {
    var lid = 20.0
    for (tt, open) in Sus.drum {
      if open {
        if t >= tt { lid = -90 + 110 * spring(t - tt, f: 5.5, z: 0.5) }
      } else if t >= tt - 0.07 {
        lid = 20 - 110 * E.quadIn(prog(t, tt - 0.07, 0.07))
      }
    }
    return lid
  }

  /// The hinge height that puts a closed laptop's front edge (at pitch 0) on a frame row.
  static func cyFor(_ p: Pose, edgeAt y: CGFloat) -> Double {
    var q = p
    q.cy = 0
    let r = Rig(q)
    let e = r.cam.project(r.edge.point(0.495 * Mac.L, Mac.T * 0.5))
    return Double(y - e.y)
  }

  /// The closed laptop's front edge on the frame at the cut (left, right, centre y).
  static func edgeAtCut() -> (CGPoint, CGPoint) {
    guard let p = pose(Sus.cut - 0.001) else { return (CGPoint(x: 510, y: 540), CGPoint(x: 1410, y: 540)) }
    let r = Rig(p)
    let a = r.cam.project(r.edge.point(0, Mac.T * 0.5)), b = r.cam.project(r.edge.point(0.99 * Mac.L, Mac.T * 0.5))
    let xf = baseCam(Sus.cut).affine()
    return (a.applying(xf), b.applying(xf))
  }

  // MARK: behind the laptop

  func back(_ ctx0: GraphicsContext) {
    var ctx = ctx0
    ctx.field(Sus.field(t), breathe: 0.5 + 0.5 * sin(2 * .pi * t))
    var w = ctx
    w.camera(cam())
    if t >= Sus.cut && t < Sus.hit + 0.001 { bars(w) }
    if t >= Sus.hit && t < Sus.reform + 0.12 { progress(w) }
    if t >= Sus.sink { timeline(w) }
  }

  /// Two bars: the closed laptop, then the pause sign, breathing, then tipping over.
  func bars(_ ctx: GraphicsContext) {
    let (a, b) = Suspend.edgeAtCut()
    // from the closed laptop's front edge (lid over base), inflated to two fat bars
    let mid = CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2)
    let len = hypot(b.x - a.x, b.y - a.y)
    let ang = atan2(Double(b.y - a.y), Double(b.x - a.x)) * 180 / .pi
    let edgeTop = Box(c: CGPoint(x: mid.x, y: mid.y - 9), w: len, h: 14, r: 7, rot: ang)
    let edgeBottom = Box(c: CGPoint(x: mid.x, y: mid.y + 9), w: len, h: 14, r: 7, rot: ang)
    let inflate = spring(t - Sus.cut, f: 3.2, z: 0.55)
    var top = Box.lerp(edgeTop, Sus.barTop, inflate)
    var bottom = Box.lerp(edgeBottom, Sus.barBottom, inflate)
    // lid and base keep sliding apart a little while they wait
    let slide = CGFloat(36 * E.sineOut(prog(t, Sus.cut, Sus.stand - Sus.cut)))
    top.c.x += slide; bottom.c.x -= slide
    // stand up into a pause sign, the bars twisting opposite ways
    let up = spring(t - Sus.stand, f: 2.4, z: 0.5)
    if t >= Sus.stand {
      top = Box.lerp(top, Sus.pauseL, up)
      bottom = Box.lerp(bottom, Sus.pauseR, up)
    }
    // breathing (slowed to a fifth from 18.75), then the lean before the hit
    let tt = t < Sus.slow ? t : Sus.slow + 0.2 * (t - Sus.slow)
    let br = CGFloat(1 + 0.025 * sin(2 * .pi * 1.0 * (tt - Sus.stand)))
    let lean = 10 * E.cubicIn(prog(t, Sus.slow, 0.25))
    let sway = 4 * sin(2 * .pi * 0.6 * (tt - Sus.stand)) * clamp01((t - Sus.stand - 0.2) / 0.3)
    let push = CGFloat(1 + 0.1 * E.sineInOut(prog(tt, Sus.stand + 0.15, 0.7)))
    for (i, b0) in [top, bottom].enumerated() {
      var b = b0
      if t >= Sus.stand {
        b.c = CGPoint(x: 960 + (b.c.x - 960) * push, y: 540 + (b.c.y - 540) * push)
        b.w *= push; b.h *= push
        let d = CGPoint(x: b.c.x - 960, y: b.c.y - 540)
        let ca = CGFloat(cos(sway * .pi / 180)), sa = CGFloat(sin(sway * .pi / 180))
        b.c = CGPoint(x: 960 + d.x * ca - d.y * sa, y: 540 + d.x * sa + d.y * ca)
        b.rot += sway
      }
      b.h *= br
      b.w *= CGFloat(1 + 0.012 * sin(2 * .pi * 1.0 * (tt - Sus.stand) + 1))
      b.rot += lean * (i == 0 ? 1 : -1)
      ctx.fill(b.path, K.ink)
    }
  }

  /// The track and its fill: exactly 0.40 s, linear.
  func progress(_ ctx: GraphicsContext) {
    let lay = spring(t - Sus.hit, f: 4, z: 0.6)
    let w = Sus.trackX1 - Sus.trackX0
    let track = Box.lerp(Box(c: CGPoint(x: 960, y: 540), w: 132, h: 440, r: 30, rot: 0),
                         Box(c: CGPoint(x: 960, y: Sus.trackY), w: w, h: 22, r: 11, rot: 0), lay)
    var tc = ctx
    tc.opacity = 0.3
    tc.fill(track.path, K.paper)
    let f = CGFloat(clamp01((t - Sus.hit) / 0.4))
    let fill = CGRect(x: Sus.trackX0, y: Sus.trackY - 11, width: w * f, height: 22)
    if f > 0 { ctx.fill(Path(roundedRect: fill, cornerRadius: 11), K.paper) }
    // the flash when it completes
    let fl = hit(t, Sus.reform, attack: 0.005, decay: 14)
    if fl > 0.01 {
      var g = ctx
      g.opacity = fl
      g.fill(Path(roundedRect: CGRect(x: Sus.trackX0 - 12, y: Sus.trackY - 23, width: w + 24, height: 46), cornerRadius: 23), K.paper)
    }
  }

  // MARK: in front

  func front(_ ctx0: GraphicsContext) {
    var w = ctx0
    w.camera(cam())
    if t >= Sus.hit && t < Sus.sink + 0.5 { seconds(w) }
    // the one-frame flash on the slam
    if t >= Sus.slam && t < Sus.slam + 1 / 60.0 {
      var f = ctx0
      f.opacity = 0.5
      f.fill(Path(CGRect(x: 0, y: 0, width: 1920, height: 1080)), K.paper)
    }
  }

  /// "0.4s": slammed in on the hit, lifted above the laptop, flattened by every shut.
  func seconds(_ ctx: GraphicsContext) {
    let num = Words.get("0.4", .serif(420)), s = Words.get("s", .serifItalic(420))
    var size: CGFloat = 560
    var base = CGPoint(x: 960, y: 640)
    // lift and shrink as the laptop opens
    let up = E.cubicInOut(prog(t, Sus.reform, 0.45))
    size = CGFloat(mix(560, 330, up))
    base.y = CGFloat(mix(640, 330, up))
    // fall into the bar as the laptop sinks
    let fall = E.expoIn(prog(t, Sus.sink, 0.38))
    base.y += CGFloat(560 * fall)
    let slam = prog(t, Sus.hit, 0.18)
    let sc = CGFloat(1 + 3 * (1 - E.expoOut(slam)))
    let sslam = prog(t, Sus.hit + eighth / 2, 0.16)
    let ssc = CGFloat(1 + 2 * (1 - E.expoOut(sslam)))
    // squash with the lid: flat when shut, overshooting when it springs open
    var sy: CGFloat = 1
    if t >= 20.0 - 0.08 && t < Sus.sink {
      let closed = (20 - Suspend.drumLid(t)) / 110
      sy = CGFloat(max(0.15, 1 - 0.85 * closed))
    }
    let kN = size / Fonts.refSize
    let wN = num.width * kN, wS = s.width * kN * 0.92
    let x0 = base.x - (wN + wS) / 2
    var c = ctx
    if fall > 0 {
      c.clip(to: Path(CGRect(x: 0, y: 0, width: 1920, height: max(0, barTop() - 2))))
    }
    var a = c
    a.scale(sc, sc * sy, about: CGPoint(x: x0 + wN / 2, y: base.y))
    a.word(num, size: size, at: CGPoint(x: x0, y: base.y), anchor: .left, color: Sus.field(t).light ? K.ink : K.paper)
    if t >= Sus.hit + eighth / 2 {
      var b = c
      b.scale(ssc, ssc * sy, about: CGPoint(x: x0 + wN + wS / 2, y: base.y))
      b.word(s, size: size, at: CGPoint(x: x0 + wN + size * 0.01, y: base.y), anchor: .left, color: Sus.field(t).light ? K.coral : K.paper.opacity(0.85))
    }
  }

  // MARK: the bar becomes the timeline

  func barTop() -> CGFloat {
    let y = CGFloat(mix(1240, Double(Sus.lineY), E.expoOut(prog(t, Sus.sink + 0.08, 0.34))))
    return y - 11
  }

  func timeline(_ ctx: GraphicsContext) {
    let y = barTop() + 11
    // squash on 21.5, then the ends shoot past the frame
    let sq = hit(t, Sus.stretch, attack: 0.04, decay: 10)
    let shoot = E.expoIn(prog(t, Sus.stretch + 0.06, 0.32))
    let half = CGFloat(450 * (1 + 0.15 * sq)) + CGFloat(1300 * shoot)
    let h = CGFloat(22 * (1 - 0.1 * sq)) * CGFloat(1 - 0.82 * E.cubicInOut(prog(t, Sus.stretch + 0.2, 0.3)))
    var tr = ctx
    tr.opacity = 0.16
    tr.fill(Path(roundedRect: CGRect(x: 960 - half, y: y - h / 2, width: 2 * half, height: h), cornerRadius: h / 2), K.ink)
    // the fill: full, then drains backwards to the playhead's start
    let drain = E.cubicInOut(prog(t, Sus.stretch + 0.1, 0.4))
    let right = CGFloat(mix(Double(960 + half), Double(Snap.playheadX(Sus.ticks)), drain))
    let left = 960 - half
    ctx.fill(Path(roundedRect: CGRect(x: left, y: y - h / 2, width: max(0, right - left), height: h), cornerRadius: h / 2), K.ink)
    // ticks sprout in a wave; the fill's edge becomes the playhead
    if t >= Sus.ticks - 0.1 {
      Snap.ticks(ctx, t: t, y: y, color: K.ink, grow: { x in E.backOut(prog(t, Sus.ticks + Double(x / 1920) * 0.35, 0.22)) })
      let ph = E.backOut(prog(t, Sus.ticks, 0.25))
      Snap.playhead(ctx, x: right, y: y, height: CGFloat(200 * ph), color: K.coral)
    }
  }

  static func fieldAt(_ t: Double, _ p: CGPoint) -> Field { Sus.field(t) }
}
