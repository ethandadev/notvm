import SwiftUI

// The camera never stops: a sum-of-sines drift, a pump on every kick, shakes that decay, and
// whatever the chapter layers on top (pushes, pans, rolls, whips, fly-throughs). Layers carry a
// depth so nearer things travel further (parallax).

struct Cam {
  var x: CGFloat = 0          // world offset, px
  var y: CGFloat = 0
  var rot: Double = 0         // degrees
  var zoom: CGFloat = 1
  var pivot = CGPoint(x: 960, y: 540)

  /// World to frame for a layer at `depth` (1 is the main plane, >1 nearer, <1 farther).
  func affine(depth: CGFloat = 1) -> CGAffineTransform {
    let z = 1 + (zoom - 1) * depth
    var m = CGAffineTransform(translationX: pivot.x + x * depth, y: pivot.y + y * depth)
    m = m.rotated(by: CGFloat(rot * .pi / 180) * min(1, depth))
    m = m.scaledBy(x: z, y: z)
    m = m.translatedBy(x: -pivot.x, y: -pivot.y)
    return m
  }

  /// Where a world point lands on the frame.
  func project(_ p: CGPoint, depth: CGFloat = 1) -> CGPoint { p.applying(affine(depth: depth)) }
}

/// Impacts that shake the camera: (time, amplitude in px, decay per second).
let shakes: [(Double, Double, Double)] = [
  (2.0, 8, 10), (9.5, 8, 9), (17.5, 10, 9), (19.0, 5, 10), (20.0, 4, 12), (20.5, 4, 12), (20.75, 4, 12),
  (24.5, 3, 6), (28.5, 6, 9), (30.5, 9, 9), (39.0, 4, 10),
]

/// How hard the kick pumps the zoom at t (fraction of scale).
func pumpAmount(_ t: Double) -> Double {
  if t < 4.0 { return 0.004 }
  if t >= 18.0 && t < 19.5 { return 0 }          // the pause holds its breath
  if t >= 20.0 && t < 21.0 { return 0.03 }       // the lid drum doubles it
  if t >= 22.5 && t < 28.5 { return 0.009 }      // half time
  if t >= 39.5 { return 0.007 }
  return 0.015
}

/// The always-on part of the camera at t.
func baseCam(_ t: Double) -> Cam {
  var c = Cam()
  let tau = 2 * Double.pi
  c.x = CGFloat(14 * (0.62 * sin(tau * 0.11 * t + 0.4) + 0.38 * sin(tau * 0.27 * t + 2.1)))
  c.y = CGFloat(10 * (0.6 * sin(tau * 0.09 * t + 1.7) + 0.4 * sin(tau * 0.23 * t + 0.3)))
  c.rot = 0.8 * (0.65 * sin(tau * 0.07 * t + 0.9) + 0.35 * sin(tau * 0.19 * t + 2.6))
  c.zoom = CGFloat(1.015 + 0.015 * sin(tau * 0.05 * t + 0.2))
  // the kick pump: up on the beat, back within it
  c.zoom *= CGFloat(1 + pumpAmount(t) * kickEnv(t, decay: 7))
  // shakes
  var sx = 0.0, sy = 0.0, sr = 0.0
  for (i, s) in shakes.enumerated() where t >= s.0 && t < s.0 + 1.2 {
    let a = s.1 * exp(-s.2 * (t - s.0))
    sx += a * vnoise((t - s.0) * 38, seed: 100 + i)
    sy += a * vnoise((t - s.0) * 38, seed: 200 + i)
    sr += a * 0.08 * vnoise((t - s.0) * 30, seed: 300 + i)
  }
  c.x += CGFloat(sx); c.y += CGFloat(sy); c.rot += sr
  return c
}

/// Adds a chapter move to the base camera.
func + (a: Cam, b: Cam) -> Cam {
  var c = a
  c.x += b.x; c.y += b.y; c.rot += b.rot; c.zoom *= b.zoom
  return c
}

extension GraphicsContext {
  /// Applies the camera for a layer at `depth`.
  mutating func camera(_ c: Cam, depth: CGFloat = 1) { concatenate(c.affine(depth: depth)) }
}
