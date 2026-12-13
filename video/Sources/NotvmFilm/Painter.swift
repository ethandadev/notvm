import Foundation
import CoreGraphics

// Large smooth fields are painted here in floating point, never through 8-bit gradients, so
// they can be dithered: the paper, the aurora, the finale panel and the two wallpapers.

typealias RGB = (Float, Float, Float)

@inline(__always) func srgb(_ r: Double, _ g: Double, _ b: Double) -> RGB { (Float(r / 255), Float(g / 255), Float(b / 255)) }
@inline(__always) func lerp3(_ a: RGB, _ b: RGB, _ t: Float) -> RGB { (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t) }
@inline(__always) func smooth(_ e0: Float, _ e1: Float, _ x: Float) -> Float {
  let t = min(1, max(0, (x - e0) / (e1 - e0))); return t * t * (3 - 2 * t)
}

/// Runs `body(y)` for every row on all cores.
func parallelRows(_ h: Int, _ body: (Int) -> Void) {
  let chunks = 32
  DispatchQueue.concurrentPerform(iterations: chunks) { c in
    let a = c * h / chunks, b = (c + 1) * h / chunks
    for y in a..<b { body(y) }
  }
}

/// A cheap, good PRNG for dither.
struct PCG {
  var state: UInt64
  init(seed: UInt64) { state = seed &* 6364136223846793005 &+ 1442695040888963407 }
  @inline(__always) mutating func next() -> UInt32 {
    let old = state
    state = old &* 6364136223846793005 &+ 1442695040888963407
    let xs = UInt32(truncatingIfNeeded: ((old >> 18) ^ old) >> 27)
    let rot = UInt32(truncatingIfNeeded: old >> 59)
    return (xs >> rot) | (xs << ((~rot &+ 1) & 31))
  }
  /// Uniform in [0, 1).
  @inline(__always) mutating func unit() -> Float { Float(next() >> 8) * (1.0 / 16777216.0) }
}

/// Paints w×h pixels with `color(x, y)` (normalised 0...1 sRGB) and returns an opaque 8-bit
/// image with TPDF dither, so smooth gradients never band.
func paintImage(width w: Int, height h: Int, seed: UInt64, _ color: (Float, Float) -> RGB) -> CGImage {
  var bytes = [UInt8](repeating: 255, count: w * h * 4)
  bytes.withUnsafeMutableBufferPointer { buf in
    let base = buf.baseAddress!
    parallelRows(h) { y in
      var rng = PCG(seed: seed &+ UInt64(y) &* 0x9E3779B97F4A7C15)
      let row = base + y * w * 4
      for x in 0..<w {
        let c = color(Float(x) + 0.5, Float(y) + 0.5)
        let n0 = (rng.unit() + rng.unit() - 1) * 1.5, n1 = (rng.unit() + rng.unit() - 1) * 1.5, n2 = (rng.unit() + rng.unit() - 1) * 1.5
        row[x * 4] = UInt8(clamping: Int((c.0 * 255 + n0 + 0.5).rounded(.down)))
        row[x * 4 + 1] = UInt8(clamping: Int((c.1 * 255 + n1 + 0.5).rounded(.down)))
        row[x * 4 + 2] = UInt8(clamping: Int((c.2 * 255 + n2 + 0.5).rounded(.down)))
        row[x * 4 + 3] = 255
      }
    }
  }
  let provider = CGDataProvider(data: Data(bytes) as CFData)!
  return CGImage(width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4,
                 space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
                 provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)!
}

// MARK: - Wallpapers

enum Wallpaper {
  /// A KDE-like night wallpaper: deep blue into indigo, with two soft diagonal ribbons.
  static func linux(width w: Int, height h: Int) -> CGImage {
    let c0 = srgb(13, 42, 74), c1 = srgb(27, 94, 140), c2 = srgb(58, 47, 122)
    let warmA = srgb(255, 122, 89), warmB = srgb(255, 95, 162), cool = srgb(150, 210, 255)
    let W = Float(w), H = Float(h)
    return paintImage(width: w, height: h, seed: 11) { x, y in
      let u = x / W, v = y / H
      // base: top-left deep blue, a lighter band across the middle-right, indigo at the bottom
      var c = lerp3(c0, c1, smooth(0, 1, 0.75 * u + 0.45 * (1 - abs(v - 0.45) * 1.6)))
      c = lerp3(c, c2, smooth(0.35, 1.05, v * 0.9 + (1 - u) * 0.25))
      // glow behind the ribbons
      let gd = hypot((u - 0.62) * 1.4, v - 0.55)
      c = lerp3(c, srgb(60, 120, 190), 0.22 * max(0, 1 - gd / 0.55))
      // ribbon 1: warm, sweeping up from lower left
      let yc1 = 0.98 - 0.62 * u + 0.10 * sin(3.1 * u + 0.4)
      let slope1: Float = -0.62 + 0.31 * cos(3.1 * u + 0.4)
      let d1 = abs(v - yc1) / sqrt(1 + slope1 * slope1 * (W / H) * (W / H) / 1.0)
      let core1 = exp(-pow(d1 / 0.030, 2)), soft1 = exp(-pow(d1 / 0.11, 2))
      let warm = lerp3(warmA, warmB, smooth(0.1, 0.9, u))
      c = lerp3(c, warm, 0.30 * soft1 * smooth(0.0, 0.35, u + 0.1))
      c = lerp3(c, lerp3(warm, (1, 0.93, 0.88), 0.35), 0.55 * core1 * smooth(0.0, 0.3, u + 0.05))
      // ribbon 2: cool and thin, a little above
      let yc2 = 0.90 - 0.70 * u + 0.08 * sin(2.4 * u + 1.6)
      let d2 = abs(v - yc2) * 0.8
      let core2 = exp(-pow(d2 / 0.012, 2)), soft2 = exp(-pow(d2 / 0.06, 2))
      c = lerp3(c, cool, 0.16 * soft2 + 0.45 * core2 * smooth(0.15, 0.6, u))
      return c
    }
  }

  /// A Windows 11-like bloom: translucent petals from deep blue to ice on navy.
  static func windows(width w: Int, height h: Int) -> CGImage {
    let navy0 = srgb(4, 14, 44), navy1 = srgb(10, 42, 110)
    let deep = srgb(10, 42, 110), mid = srgb(47, 155, 255), ice = srgb(191, 226, 255)
    let W = Float(w), H = Float(h)
    let cx: Float = 0.5, cy: Float = 0.66
    struct Petal { var ang: Float; var len: Float; var wid: Float; var alpha: Float }
    let petals: [Petal] = [
      Petal(ang: -78, len: 0.52, wid: 0.15, alpha: 0.55), Petal(ang: 78, len: 0.52, wid: 0.15, alpha: 0.55),
      Petal(ang: -52, len: 0.62, wid: 0.17, alpha: 0.62), Petal(ang: 52, len: 0.62, wid: 0.17, alpha: 0.62),
      Petal(ang: -25, len: 0.70, wid: 0.18, alpha: 0.7), Petal(ang: 25, len: 0.70, wid: 0.18, alpha: 0.7),
      Petal(ang: 0, len: 0.74, wid: 0.19, alpha: 0.8),
    ]
    let aspect = W / H
    return paintImage(width: w, height: h, seed: 23) { x, y in
      let u = x / W, v = y / H
      let rd = hypot((u - cx) * aspect, v - cy)
      var c = lerp3(navy1, navy0, smooth(0.0, 1.1, rd))
      for p in petals {
        let a = p.ang * .pi / 180
        // petal axis points up, rotated by a
        let dx = (u - cx) * aspect, dy = v - cy
        let s = (dx * sin(a) - dy * cos(a)) / p.len          // along the petal, 0 at centre, 1 at tip
        let l = (dx * cos(a) + dy * sin(a)) / p.wid          // across
        if s <= 0 || s >= 1.05 { continue }
        let half = pow(max(0, sin(Float.pi * min(1, s))), 0.75) * (1 - 0.25 * s)
        let edge = abs(l) - half
        let alpha = p.alpha * smooth(0.06, -0.06, edge)
        if alpha <= 0 { continue }
        // folded ribbon look: brighter along one edge and toward the tip
        let side = smooth(-1, 1, l / max(0.05, half))
        var col = lerp3(deep, mid, smooth(0.0, 0.7, s))
        col = lerp3(col, ice, 0.75 * smooth(0.55, 1.0, side) * smooth(0.15, 0.8, s))
        col = lerp3(col, ice, 0.5 * smooth(0.04, 0.0, abs(edge)) )
        c = lerp3(c, col, alpha)
      }
      // soft light at the heart of the bloom
      c = lerp3(c, ice, 0.25 * max(0, 1 - hypot((u - cx) * aspect, v - cy + 0.02) / 0.18))
      return c
    }
  }
}
