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

  @ViewBuilder var scene: some View {
    switch t {
    case ..<4.0: Ignition(t: t)
    default: Placeholder(t: t)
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
  default: return .ink
  }
}

/// Motion blur: how many subframes the frame at t is blended from (4 for fast moves, 8 for
/// whips, slams and fly-throughs, 1 when nothing moves fast).
enum Shutter {
  static let windows: [(Double, Double, Int)] = [
    (0.0, 0.16, 8), (0.38, 0.66, 8), (0.84, 1.2, 12), (1.48, 1.86, 6), (1.9, 2.1, 8),
    (2.84, 3.0, 4), (3.0, 3.3, 4), (3.5, 4.0, 10),
  ]

  static func subframes(_ t: Double) -> Int {
    var n = 1
    for w in windows where t >= w.0 && t < w.1 { n = max(n, w.2) }
    return n
  }
}
