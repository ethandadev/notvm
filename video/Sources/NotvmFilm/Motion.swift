import SwiftUI

// Motion that reacts to itself: a moving thing leans and squashes along its direction of travel
// (skewX = k·vx, scaleX down by up to 15%), and lands with a squash.

/// Velocity of a scalar function of time, by central difference.
@inline(__always) func velocity(_ f: (Double) -> Double, _ t: Double, h: Double = 1.0 / 240) -> Double {
  (f(t + h) - f(t - h)) / (2 * h)
}

/// The lean and squash for something moving at (vx, vy) px/s.
struct Lean {
  var skew: Double       // degrees
  var sx: CGFloat
  var sy: CGFloat

  static func of(vx: Double, vy: Double = 0, k: Double = 0.006, maxSkew: Double = 20, maxSquash: Double = 0.15) -> Lean {
    let skew = clamp(-vx * k, -maxSkew, maxSkew)
    let speed = hypot(vx, vy)
    let sq = min(maxSquash, speed / 9000)
    // stretch along the dominant direction, squash across it
    if abs(vx) >= abs(vy) {
      return Lean(skew: skew, sx: CGFloat(1 + sq * 0.6), sy: CGFloat(1 - sq))
    }
    return Lean(skew: skew, sx: CGFloat(1 - sq), sy: CGFloat(1 + sq * 0.6))
  }
}

/// A landing squash after an impact at t0 (scaleY; scaleX is its inverse-ish).
func landing(_ t: Double, _ t0: Double, amount: Double = 0.12, f: Double = 4.5, decay: Double = 8) -> (CGFloat, CGFloat) {
  if t < t0 { return (1, 1) }
  let w = wobble(t, t0, f: f, decay: decay)
  let sy = 1 - amount * w
  return (CGFloat(1 + 0.6 * (1 - sy)), CGFloat(sy))
}
