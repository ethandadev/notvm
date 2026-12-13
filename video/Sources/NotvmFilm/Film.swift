import SwiftUI

// The whole reel as one view of t: the scene of the moment (each draws its own full-bleed field
// and camera) and the HUD chrome on top.

struct Film: View {
  let t: Double

  var body: some View {
    ZStack(alignment: .topLeading) {
      if t >= filmLength {
        Color.black
      } else {
        scene
        HUD(t: t, fieldAt: { fieldAt(t, $0) })
      }
    }
    .frame(width: Frame.w, height: Frame.h, alignment: .topLeading)
    .clipped()
  }

  /// Frames that show the 3D laptop (drawn with projectionEffect).
  static func projected(_ t: Double) -> Bool { t >= 16.0 && t < 17.5 || t >= 19.3 && t < 21.4 }

  @ViewBuilder var scene: some View {
    switch t {
    case ..<4.0: Ignition(t: t)
    case ..<11.0: Disguise(t: t)
    case ..<17.0: TwoWorlds(t: t)
    case ..<22.5: Suspend(t: t)
    case ..<28.5: Snapshot(t: t)
    case ..<34.5: Speed(t: t)
    case ..<39.5: Dashboard(t: t)
    default: Finale(t: t)
    }
  }
}

struct Placeholder: View {
  let t: Double
  var body: some View {
    Canvas { ctx, _ in
      ctx.field(.ink)
      let w = Words.get(chapters[chapterIndex(t)].label, .compressed(900))
      ctx.word(w, size: 120, at: CGPoint(x: 960, y: 580), color: K.paper)
    }
    .frame(width: 1920, height: 1080)
  }
}

/// The field under a point of the frame at t, so the HUD can read ink or paper on it.
func fieldAt(_ t: Double, _ p: CGPoint) -> Field {
  switch t {
  case ..<4.0: return Ignition.fieldAt(t, p)
  case ..<11.0: return Disguise.fieldAt(t, p)
  case ..<17.0: return TwoWorlds.fieldAt(t, p)
  case ..<22.5: return Suspend.fieldAt(t, p)
  case ..<28.5: return Snapshot.fieldAt(t, p)
  case ..<34.5: return Speed.fieldAt(t, p)
  case ..<39.5: return Dashboard.fieldAt(t, p)
  default: return Finale.fieldAt(t, p)
  }
}

/// Motion blur: how many subframes the frame at t is blended from (4 for fast moves, 8 for
/// whips, slams and fly-throughs, 1 when nothing moves fast).
enum Shutter {
  static let windows: [(Double, Double, Int)] = [
    (0.0, 0.16, 8), (0.38, 0.66, 8), (0.84, 1.2, 12), (1.48, 1.86, 6), (1.9, 2.1, 8),
    (2.84, 3.0, 4), (3.0, 3.3, 4), (3.5, 4.0, 10),
    (4.0, 4.24, 8), (4.44, 5.02, 8), (5.02, 5.5, 4), (5.5, 5.62, 4), (5.72, 6.12, 4), (6.12, 6.55, 4),
    (6.88, 7.88, 6), (7.88, 8.36, 8), (9.5, 9.75, 8), (10.0, 10.2, 4), (10.45, 11.0, 6),
    (11.0, 11.45, 8), (11.5, 11.92, 6), (11.9, 12.3, 6), (12.5, 12.9, 4), (13.0, 13.5, 8), (13.45, 13.85, 4),
    (13.98, 14.3, 4), (14.3, 14.5, 4), (15.45, 15.85, 4), (16.0, 16.15, 6), (16.15, 16.85, 12), (16.85, 17.0, 4),
    (17.38, 17.5, 8), (17.5, 17.76, 6), (17.75, 17.9, 4), (18.0, 18.3, 6), (19.0, 19.2, 8), (19.4, 19.8, 6),
    (19.92, 21.0, 4), (21.0, 21.45, 6), (21.5, 21.95, 6), (22.0, 22.3, 4),
    (22.5, 25.0, 2), (24.75, 25.0, 4), (25.0, 25.32, 10), (25.25, 25.8, 4), (26.0, 26.35, 4), (26.5, 27.95, 4), (28.0, 28.5, 4),
    (28.5, 28.9, 4), (29.0, 29.6, 4), (30.0, 30.5, 8), (30.5, 30.7, 8), (31.0, 31.42, 6), (31.5, 32.0, 4), (32.5, 32.9, 4),
    (32.7, 33.5, 2), (33.5, 34.5, 4), (34.5, 35.6, 4), (35.4, 37.45, 2), (37.5, 37.95, 4), (38.0, 38.55, 10), (38.55, 39.0, 6),
    (38.9, 39.1, 8), (39.1, 39.3, 4), (40.0, 40.6, 4), (41.0, 41.35, 4), (42.95, 43.4, 2), (45.5, 45.8, 4),
  ]

  static func subframes(_ t: Double) -> Int {
    var n = 1
    for w in windows where t >= w.0 && t < w.1 { n = max(n, w.2) }
    return n
  }

  /// Hard cuts: the countdown's fields, scene changes, the flips, the field swap, the slam, the
  /// stop-hit, the drum, the strike. A frame's subframes never reach across one, so the frame on
  /// a cut is clean instead of a double exposure of the two shots.
  static let cuts: [Double] = [
    0.5, 1.0, 1.5, 4.0, 7.0, 7.25, 7.5, 7.75, 8.0, 10.0, 11.0, 12.0, 17.0, 17.5, 19.0,
    20.0, 20.25, 20.5, 20.625, 20.75, 20.875, 21.0, 22.5, 28.375, 28.5, 30.0, 34.5, 39.0, 39.5, 46.0,
  ]

  /// The open interval of the shot that t belongs to.
  static func shot(_ t: Double) -> (Double, Double) {
    var lo = -Double.infinity, hi = Double.infinity
    for c in cuts {
      if c <= t { lo = max(lo, c) } else { hi = min(hi, c) }
    }
    return (lo, hi)
  }
}
