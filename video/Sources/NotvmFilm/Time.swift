import Foundation

// Timing. Every value in the film is a pure function of t (seconds), built from these.
// The reel runs at 120 BPM: a beat is half a second, a bar two seconds.

let bpm = 120.0
let beat = 0.5
let bar = 2.0
let eighth = 0.25
let sixteenth = 0.125
let filmLength = 46.0

@inline(__always) func clamp01(_ x: Double) -> Double { x < 0 ? 0 : (x > 1 ? 1 : x) }
@inline(__always) func clamp(_ x: Double, _ a: Double, _ b: Double) -> Double { x < a ? a : (x > b ? b : x) }
@inline(__always) func mix(_ a: Double, _ b: Double, _ t: Double) -> Double { a + (b - a) * t }
@inline(__always) func mixf(_ a: CGFloat, _ b: CGFloat, _ t: Double) -> CGFloat { a + (b - a) * CGFloat(t) }

/// Linear progress of t through [a, a + duration], clamped.
@inline(__always) func prog(_ t: Double, _ a: Double, _ duration: Double) -> Double { clamp01((t - a) / duration) }

/// Smoothstep from a to b.
@inline(__always) func span(_ t: Double, _ a: Double, _ b: Double) -> Double {
  let x = clamp01((t - a) / (b - a))
  return x * x * (3 - 2 * x)
}

/// 1 inside [a, b), else 0.
@inline(__always) func inside(_ t: Double, _ a: Double, _ b: Double) -> Bool { t >= a && t < b }

typealias EaseFn = (Double) -> Double

/// Easing curves on [0, 1]. Arrivals use expo-out, exits expo-in, camera moves cubic in-out.
enum E {
  static func linear(_ x: Double) -> Double { clamp01(x) }
  static func quadIn(_ x: Double) -> Double { let u = clamp01(x); return u * u }
  static func quadOut(_ x: Double) -> Double { let u = 1 - clamp01(x); return 1 - u * u }
  static func cubicIn(_ x: Double) -> Double { let u = clamp01(x); return u * u * u }
  static func cubicOut(_ x: Double) -> Double { let u = 1 - clamp01(x); return 1 - u * u * u }
  static func cubicInOut(_ x: Double) -> Double {
    let u = clamp01(x)
    return u < 0.5 ? 4 * u * u * u : 1 - pow(-2 * u + 2, 3) / 2
  }
  static func quartIn(_ x: Double) -> Double { let u = clamp01(x); return u * u * u * u }
  static func quartOut(_ x: Double) -> Double { let u = 1 - clamp01(x); return 1 - u * u * u * u }
  static func quartInOut(_ x: Double) -> Double {
    let u = clamp01(x)
    return u < 0.5 ? 8 * u * u * u * u : 1 - pow(-2 * u + 2, 4) / 2
  }
  static func quintOut(_ x: Double) -> Double { let u = 1 - clamp01(x); return 1 - u * u * u * u * u }
  /// Normalised so it really reaches 0 and 1.
  static func expoOut(_ x: Double) -> Double {
    let u = clamp01(x)
    return (1 - pow(2, -10 * u)) / (1 - pow(2, -10))
  }
  static func expoIn(_ x: Double) -> Double {
    let u = clamp01(x)
    return (pow(2, 10 * u - 10) - pow(2, -10)) / (1 - pow(2, -10))
  }
  static func expoInOut(_ x: Double) -> Double {
    let u = clamp01(x)
    return u < 0.5 ? expoIn(2 * u) / 2 : 0.5 + expoOut(2 * u - 1) / 2
  }
  static func sineInOut(_ x: Double) -> Double { 0.5 - 0.5 * cos(Double.pi * clamp01(x)) }
  static func sineOut(_ x: Double) -> Double { sin(Double.pi / 2 * clamp01(x)) }
  static func sineIn(_ x: Double) -> Double { 1 - cos(Double.pi / 2 * clamp01(x)) }
  static func backOut(_ x: Double) -> Double { backOut(x, 1.70158) }
  static func backOut(_ x: Double, _ s: Double) -> Double {
    let u = clamp01(x) - 1
    return 1 + (s + 1) * u * u * u + s * u * u
  }
  static func backIn(_ x: Double) -> Double {
    let u = clamp01(x), s = 1.70158
    return (s + 1) * u * u * u - s * u * u
  }
  static func smooth(_ x: Double) -> Double { let u = clamp01(x); return u * u * (3 - 2 * u) }
  static func smoother(_ x: Double) -> Double { let u = clamp01(x); return u * u * u * (u * (6 * u - 15) + 10) }
}

/// Eased progress through [start, start + duration].
@inline(__always) func ease(_ t: Double, _ start: Double, _ duration: Double, _ curve: EaseFn = E.cubicInOut) -> Double {
  curve(prog(t, start, duration))
}

/// A tween from a to b over [t0, t0 + d].
@inline(__always) func tw(_ t: Double, _ t0: Double, _ d: Double, _ a: Double, _ b: Double, _ e: EaseFn = E.cubicInOut) -> Double {
  a + (b - a) * e(prog(t, t0, d))
}

// MARK: - Springs (closed form, so any frame gets the same answer on its own)

/// Step response of a damped spring from 0 toward 1, `f` its natural frequency in Hz and `z` its
/// damping ratio. 0 for t <= 0.
func spring(_ t: Double, f: Double = 2.4, z: Double = 0.6) -> Double {
  if t <= 0 { return 0 }
  let w = 2 * Double.pi * f
  if z < 1 {
    let wd = w * sqrt(1 - z * z)
    return 1 - exp(-z * w * t) * (cos(wd * t) + (z * w / wd) * sin(wd * t))
  }
  return 1 - exp(-w * t) * (1 + w * t)
}

/// Its velocity (per second, for a unit step).
func springVel(_ t: Double, f: Double = 2.4, z: Double = 0.6) -> Double {
  if t <= 0 { return 0 }
  let w = 2 * Double.pi * f
  if z < 1 {
    let wd = w * sqrt(1 - z * z)
    return exp(-z * w * t) * (w * w / wd) * sin(wd * t)
  }
  return w * w * t * exp(-w * t)
}

/// A spring whose target steps through `keys` (time, value): the responses superpose, so the
/// motion stays continuous through every change of target.
func springChain(_ t: Double, _ keys: [(Double, Double)], f: Double = 2.4, z: Double = 0.6) -> Double {
  guard var prev = keys.first?.1 else { return 0 }
  var v = prev
  for k in keys.dropFirst() {
    v += (k.1 - prev) * spring(t - k.0, f: f, z: z)
    prev = k.1
  }
  return v
}

/// A spring from `a` to `b` released at t0.
@inline(__always) func springTo(_ t: Double, _ t0: Double, _ a: Double, _ b: Double, f: Double = 2.4, z: Double = 0.6) -> Double {
  a + (b - a) * spring(t - t0, f: f, z: z)
}

/// A damped wobble after an impact at t0: starts at amplitude 1 and rings down.
func wobble(_ t: Double, _ t0: Double, f: Double = 6, decay: Double = 6) -> Double {
  if t < t0 { return 0 }
  let u = t - t0
  return exp(-decay * u) * cos(2 * Double.pi * f * u)
}

/// A one-shot hit envelope: fast attack, exponential decay.
func hit(_ t: Double, _ t0: Double, attack: Double = 0.015, decay: Double = 8) -> Double {
  if t < t0 { return 0 }
  let u = t - t0
  if u < attack { return E.sineOut(u / attack) }
  return exp(-decay * (u - attack))
}

// MARK: - Keyframe tracks

/// A keyframed value: each key says when the value arrives there and on which curve it travels.
struct Track {
  struct Key { let t: Double; let v: Double; let e: EaseFn }
  let keys: [Key]
  init(_ v0: Double, _ rest: [(Double, Double, EaseFn)]) {
    var k = [Key(t: -1e9, v: v0, e: E.linear)]
    for r in rest { k.append(Key(t: r.0, v: r.1, e: r.2)) }
    keys = k
  }
  /// Keys are (start time of the move, duration, target, curve).
  init(_ v0: Double, moves: [(Double, Double, Double, EaseFn)]) {
    var k = [Key(t: -1e9, v: v0, e: E.linear)]
    for m in moves {
      k.append(Key(t: m.0, v: k.last!.v, e: E.linear))
      k.append(Key(t: m.0 + m.1, v: m.2, e: m.3))
    }
    keys = k
  }
  func at(_ t: Double) -> Double {
    if t <= keys[0].t { return keys[0].v }
    for i in 1..<keys.count where t < keys[i].t {
      let a = keys[i - 1], b = keys[i]
      let x = (t - a.t) / (b.t - a.t)
      return a.v + (b.v - a.v) * b.e(x)
    }
    return keys.last!.v
  }
}

// MARK: - The beat

/// Index of the beat at t and how far into it we are (0...1).
@inline(__always) func beatPhase(_ t: Double, unit: Double = beat) -> (Int, Double) {
  let b = (t / unit).rounded(.down)
  return (Int(b), t / unit - b)
}

/// The kick envelope: jumps on every beat and decays within it.
func kickEnv(_ t: Double, decay: Double = 9) -> Double {
  let (_, ph) = beatPhase(t)
  let u = ph * beat
  if u < 0.012 { return E.sineOut(u / 0.012) }
  return exp(-decay * (u - 0.012))
}

/// Deterministic hash noise in [0, 1).
@inline(__always) func hash01(_ a: Int, _ b: Int = 0, _ c: Int = 0) -> Double {
  var h = UInt64(bitPattern: Int64(a &* 73856093 ^ b &* 19349663 ^ c &* 83492791))
  h ^= h >> 33; h &*= 0xff51afd7ed558ccd; h ^= h >> 33; h &*= 0xc4ceb9fe1a85ec53; h ^= h >> 33
  return Double(h >> 11) / Double(1 << 53)
}

/// Smooth value noise in [-1, 1] (for drifts that never repeat exactly).
func vnoise(_ x: Double, seed: Int) -> Double {
  let i = Int(x.rounded(.down)), f = x - x.rounded(.down)
  let a = hash01(i, seed) * 2 - 1, b = hash01(i + 1, seed) * 2 - 1
  let s = f * f * (3 - 2 * f)
  return a + (b - a) * s
}
