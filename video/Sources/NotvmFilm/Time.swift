import Foundation

// Timing. Every value in the film is a pure function of t (seconds), built from these.

let bpm = 96.0
let beat = 60.0 / bpm          // 0.625 s
let bar = beat * 4             // 2.5 s
let sixteenth = beat / 4       // 0.15625 s

@inline(__always) func clamp01(_ x: Double) -> Double { x < 0 ? 0 : (x > 1 ? 1 : x) }
@inline(__always) func clamp(_ x: Double, _ a: Double, _ b: Double) -> Double { x < a ? a : (x > b ? b : x) }
@inline(__always) func mix(_ a: Double, _ b: Double, _ t: Double) -> Double { a + (b - a) * t }
@inline(__always) func mixf(_ a: CGFloat, _ b: CGFloat, _ t: Double) -> CGFloat { a + (b - a) * CGFloat(t) }

/// Linear progress of t through [a, a + duration], clamped.
@inline(__always) func prog(_ t: Double, _ a: Double, _ duration: Double) -> Double { clamp01((t - a) / duration) }

/// story.js span(): how far t has got from a to b, eased at both ends (smoothstep).
@inline(__always) func span(_ t: Double, _ a: Double, _ b: Double) -> Double {
  let x = clamp01((t - a) / (b - a))
  return x * x * (3 - 2 * x)
}

@inline(__always) func cubicOut(_ x: Double) -> Double { let u = 1 - clamp01(x); return 1 - u * u * u }
@inline(__always) func sineInOut(_ x: Double) -> Double { 0.5 - 0.5 * cos(Double.pi * clamp01(x)) }

/// A CSS cubic-bezier timing curve, solved for y at a given x.
struct Bezier: Sendable {
  let x1, y1, x2, y2: Double
  init(_ x1: Double, _ y1: Double, _ x2: Double, _ y2: Double) { self.x1 = x1; self.y1 = y1; self.x2 = x2; self.y2 = y2 }

  @inline(__always) private func bx(_ s: Double) -> Double { let u = 1 - s; return 3 * u * u * s * x1 + 3 * u * s * s * x2 + s * s * s }
  @inline(__always) private func by(_ s: Double) -> Double { let u = 1 - s; return 3 * u * u * s * y1 + 3 * u * s * s * y2 + s * s * s }
  @inline(__always) private func dbx(_ s: Double) -> Double { let u = 1 - s; return 3 * u * u * x1 + 6 * u * s * (x2 - x1) + 3 * s * s * (1 - x2) }

  func callAsFunction(_ xIn: Double) -> Double {
    let x = clamp01(xIn)
    if x == 0 || x == 1 { return x }
    var s = x
    for _ in 0..<8 {
      let e = bx(s) - x
      if abs(e) < 1e-7 { return by(s) }
      let d = dbx(s)
      if abs(d) < 1e-6 { break }
      s -= e / d
    }
    var lo = 0.0, hi = 1.0
    s = x
    for _ in 0..<40 {
      let v = bx(s)
      if abs(v - x) < 1e-7 { break }
      if v < x { lo = s } else { hi = s }
      s = (lo + hi) / 2
    }
    return by(s)
  }
}

enum Ease {
  static let ease = Bezier(0.2, 0.8, 0.2, 1)          // the site's --ease
  static let spring = Bezier(0.34, 1.45, 0.5, 1)      // the site's --spring, overshoots
  static let exit = Bezier(0.4, 0, 0.2, 1)
  static let sink = Bezier(0.55, 0, 0.35, 1)
  static let push = Bezier(0.6, 0, 0.2, 1)
  static let lidClose = Bezier(0.45, 0, 0.2, 1)
}

/// Progress through [start, start + duration] on a curve.
@inline(__always) func ease(_ t: Double, _ start: Double, _ duration: Double, _ curve: Bezier = Ease.ease) -> Double {
  curve(prog(t, start, duration))
}

/// app.js spring(): stiffness and damping integrated in 4 ms substeps. Simulated from `start`
/// every time it is asked, so any frame gets the same answer on its own.
func springValue(_ t: Double, start: Double, from: Double, to: Double, stiffness k: Double, damping c: Double, velocity v0: Double = 0) -> Double {
  if t <= start { return from }
  var x = from, v = v0
  var left = t - start
  while left > 1e-12 {
    let h = min(left, 0.004)
    v += ((to - x) * k - v * c) * h
    x += v * h
    left -= h
  }
  return x
}

/// Velocity of the same spring, for motion-dependent effects.
func springState(_ t: Double, start: Double, from: Double, to: Double, stiffness k: Double, damping c: Double) -> (x: Double, v: Double) {
  if t <= start { return (from, 0) }
  var x = from, v = 0.0
  var left = t - start
  while left > 1e-12 {
    let h = min(left, 0.004)
    v += ((to - x) * k - v * c) * h
    x += v * h
    left -= h
  }
  return (x, v)
}

/// A spring whose target moves: target(t) is sampled at every substep.
func springFollow(_ t: Double, start: Double, from: Double, stiffness k: Double, damping c: Double, target: (Double) -> Double) -> (x: Double, v: Double) {
  if t <= start { return (from, 0) }
  var x = from, v = 0.0, now = start
  while now < t - 1e-12 {
    let h = min(t - now, 0.004)
    v += ((target(now) - x) * k - v * c) * h
    x += v * h
    now += h
  }
  return (x, v)
}

/// A press: down over 0.08 s, then springs back over `back` seconds. 0 at rest, 1 fully pressed.
func press(_ t: Double, at: Double, back: Double = 0.35) -> Double {
  if t < at { return 0 }
  let d = t - at
  if d < 0.08 { return Ease.ease(d / 0.08) }
  return 1 - Ease.spring((d - 0.08) / back)
}

/// Deterministic hash noise in [0, 1).
@inline(__always) func hash01(_ a: Int, _ b: Int = 0, _ c: Int = 0) -> Double {
  var h = UInt64(bitPattern: Int64(a &* 73856093 ^ b &* 19349663 ^ c &* 83492791))
  h ^= h >> 33; h &*= 0xff51afd7ed558ccd; h ^= h >> 33; h &*= 0xc4ceb9fe1a85ec53; h ^= h >> 33
  return Double(h >> 11) / Double(1 << 53)
}
