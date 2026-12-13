import Foundation

// Where the laptop is at every moment: named poses joined by smoothstep, the site's curves and
// springs. Pose = {lid, pitch, yaw, zoom, cx, cy}; (cx, cy) is the projected hinge midpoint.

enum Poses {
  static let p0 = Pose(lid: -90, pitch: -38, yaw: -40, zoom: 0.72, cx: 960, cy: 520)
  static let p1 = Pose(lid: 0, pitch: -14, yaw: -20, zoom: 0.78, cx: 560, cy: 720)
  static let p1b = Pose(lid: 0, pitch: -14, yaw: -14, zoom: 0.80, cx: 560, cy: 720)
  static let p2 = Pose(lid: 0, pitch: -10, yaw: 6, zoom: 0.92, cx: 960, cy: 800)
  static let p2b = Pose(lid: 0, pitch: -10, yaw: 10, zoom: 0.84, cx: 960, cy: 830)
  static let p3 = Pose(lid: 0, pitch: -12, yaw: 26, zoom: 0.60, cx: 400, cy: 780)
  static let p4 = Pose(lid: 0, pitch: -10, yaw: 0, zoom: 0.92, cx: 960, cy: 800)
  static let dive = Pose(lid: 0, pitch: -3, yaw: 0, zoom: 1.0, cx: 960, cy: 790)
  /// The screen exactly fills the frame: 1940 wide, its bottom edge on the frame's bottom edge.
  static let full: Pose = {
    let zoom = 2.218
    let s = zoom * 900 / Mac.L
    let cy = 1080 + (Mac.T / 2 + (Mac.H - Mac.screenY - Mac.screenH)) * s
    return Pose(lid: 0, pitch: 0, yaw: 0, zoom: zoom, cx: 960, cy: cy, persp: 6000)
  }()
  static let p5 = Pose(lid: 0, pitch: -12, yaw: 0, zoom: 0.72, cx: 960, cy: 638)
  static let p6 = Pose(lid: 0, pitch: -16, yaw: 0, zoom: 0.60, cx: 960, cy: 700)
  static let p7 = Pose(lid: 0, pitch: -14, yaw: 28, zoom: 0.46, cx: 350, cy: 720)
  static let p8 = Pose(lid: 0, pitch: -10, yaw: -6, zoom: 0.50, cx: 960, cy: 400)
}

/// Height of the lid on the frame for a pose (the site's lift is a fraction of it).
func lidHeight(_ p: Pose) -> Double { 0.645 * 900 * p.zoom }

/// Zoom moves are geometric, so a push feels like constant speed toward the screen.
func zoomBlend(_ a: Pose, _ b: Pose, _ f: Double) -> Pose {
  var p = Pose.blend(a, b, f)
  p.zoom = a.zoom * pow(b.zoom / a.zoom, f)
  return p
}

/// The slow drift once the desktop fills the frame, anchored near the bottom so the taskbar stays.
func fullDrift(_ t: Double) -> Pose {
  var p = Poses.full
  let k = 1 + 0.015 * sineInOut(prog(t, 30.0, 2.5))
  p.zoom *= k
  p.cy = 1000 + (p.cy - 1000) * k
  return p
}

/// The nap springs while suspended (35 to 40 s), before the resume takes over.
func napPose(_ t: Double) -> Pose {
  var p = Poses.p5
  p.pitch = springValue(t, start: 35.0, from: -12, to: -30, stiffness: 70, damping: 16)
  p.yaw = springValue(t, start: 35.0, from: 0, to: -28, stiffness: 60, damping: 15)
  let rise = springValue(t, start: 35.0, from: 0.06, to: 0.62, stiffness: 70, damping: 16)
  p.lift = (rise - 0.06) * lidHeight(p)
  // resting: a slow float and a little turn back toward us
  let env = span(t, 37.5, 38.5)
  p.lift += 5 * sin(2 * .pi * (t - 37.5) / 2.5) * env
  p.yaw += 4 * span(t, 37.5, 40.0)
  return p
}

func lidAngle(_ t: Double) -> Double {
  if t < 2.5 { return -90 }
  if t < 35.0 { return springValue(t, start: 2.5, from: -90, to: 0, stiffness: 34, damping: 10.5) }
  if t < 40.0 {
    if t < 35.9375 { return -90 * Ease.lidClose(prog(t, 35.0, 0.9375)) }
    let u = prog(t, 35.9375, 0.2625)
    return -90 + 1.5 * sin(.pi * u) * (1 - 0.3 * u)
  }
  if t < 44.0625 { return springValue(t, start: 40.0, from: -90, to: 0, stiffness: 260, damping: 22) }
  if t < 44.375 { return -62 * Ease.lidClose(prog(t, 44.0625, 0.3125)) }
  if t < 65.0 { return springValue(t, start: 44.375, from: -62, to: 0, stiffness: 260, damping: 22) }
  return -90 * span(t, 65.0, 67.5)
}

func pose(_ t: Double) -> Pose {
  var p: Pose
  switch t {
  case ..<2.5:
    let e = ease(t, 0, 2.5)
    p = Poses.p0
    p.cy += 60 * (1 - e)
    p.zoom *= 0.94 + 0.06 * e
  case ..<5.0:
    p = Pose.blend(Poses.p0, Poses.p1, span(t, 2.5, 5.0))
  case ..<7.5:
    p = Pose.blend(Poses.p1, Poses.p1b, span(t, 5.0, 7.5))
  case ..<10.0:
    p = Pose.blend(Poses.p1b, Poses.p2, span(t, 7.5, 10.0))
  case ..<12.5:
    p = Pose.blend(Poses.p2, Poses.p2b, span(t, 10.0, 12.5))
  case ..<14.375:
    p = Pose.blend(Poses.p2b, Poses.p3, span(t, 12.5, 14.375))
  case ..<21.875:
    p = Poses.p3
    let env = span(t, 14.375, 15.4) * (1 - span(t, 20.9, 21.875))
    p.cy += 4 * sin(2 * .pi * (t - 14.375) / 3.75) * env
    p.yaw += 1.5 * sin(2 * .pi * (t - 14.375) / 5.0) * env
  case ..<25.0:
    p = Pose.blend(Poses.p3, Poses.p4, span(t, 21.875, 22.8125))
    p.yaw += 26 * span(t, 22.5, 24.375)
  case ..<27.5:
    var a = Poses.p4; a.yaw = 26
    p = Pose.blend(a, Poses.dive, span(t, 25.0, 27.5))
  case ..<30.0:
    p = zoomBlend(Poses.dive, Poses.full, Ease.push(prog(t, 27.5, 2.5)))
  case ..<32.5:
    p = fullDrift(t)
  case ..<35.0:
    p = zoomBlend(fullDrift(32.5), Poses.p5, ease(t, 32.5, 1.875))
  case ..<40.0:
    p = napPose(t)
  case ..<42.5:
    let from = napPose(40.0)
    // the site's spring curve, but the pitch eases in so the lid never overshoots into the words
    let k = Ease.spring(prog(t, 40.0, 0.75))
    p = Pose.blend(from, Poses.p5, k)
    p.pitch = mix(from.pitch, Poses.p5.pitch, ease(t, 40.0, 0.75))
    p.lift = mix(from.lift, 0, min(1, k))
    p.cx = 960 - 330 * ease(t, 40.3125, 0.9)
  case ..<52.5:
    var a = Poses.p5; a.cx = 630
    p = Pose.blend(a, Poses.p6, span(t, 42.5, 45.0))
    p.yaw += 8 * span(t, 45.0, 52.5)
  case ..<57.5:
    var a = Poses.p6; a.yaw = 8
    p = Pose.blend(a, Poses.p7, span(t, 52.5, 53.75))
    let env = span(t, 53.75, 54.6) * (1 - span(t, 56.8, 57.5))
    p.cy += 4 * sin(2 * .pi * (t - 53.75) / 3.75) * env
  case ..<65.0:
    p = Pose.blend(Poses.p7, Poses.p8, span(t, 57.5, 60.0))
    p.yaw += 12 * span(t, 60.0, 65.0)
  default:
    var a = Poses.p8; a.yaw = 6
    var b = a; b.pitch = -30; b.yaw = -28
    p = Pose.blend(a, b, span(t, 65.0, 67.5))
    p.lift = 0.3 * lidHeight(a) * span(t, 65.0, 67.5)
  }
  p.lid = lidAngle(t)
  return p
}
