import SwiftUI

// The site's aurora (app.js paint()): four soft blobs of colour drifting on slow sines. Painted in
// floating point at half resolution with TPDF dither, so it never bands, and stretched smoothly.

enum Aurora {
  static let colours: [RGB] = [srgb(154, 91, 255), srgb(255, 122, 89), srgb(47, 155, 255), srgb(255, 95, 162)]

  /// The aurora's own clock. It runs at 0.6x while the machine rests, and is integrated, so
  /// changes of speed never make it jump.
  static func clock(_ t: Double) -> Double {
    let t0 = 21.0
    if t <= 0 { return t0 + t }
    var T = t0, now = 0.0
    let h = 0.005
    while now < t {
      let step = min(h, t - now)
      let mid = now + step / 2
      let speed = 1 - 0.4 * span(mid, 37.0, 37.8) + 0.4 * span(mid, 39.6, 40.3)
      T += speed * step
      now += step
    }
    return T
  }

  struct Blob { var x: Float; var y: Float; var r: Float; var c: RGB }

  static func blobs(_ T: Double, aspectW: Float, aspectH: Float) -> [Blob] {
    (0..<4).map { i in
      let d = Double(i)
      if i == 0 {
        // a scripted path in place of the pointer
        return Blob(x: Float(0.62 + 0.12 * sin(0.21 * T)), y: Float(0.30 + 0.06 * cos(0.17 * T)), r: 0.30, c: colours[0])
      }
      return Blob(x: Float(0.5 + 0.42 * sin(T * (0.11 + d * 0.03) + d * 2)), y: Float(0.32 + 0.24 * cos(T * (0.13 + d * 0.02) + d)),
                  r: 0.38, c: colours[i])
    }
  }

  /// Paints the aurora over a flat background. `alpha` is the centre alpha (0.5 soft, 0.85 strong),
  /// `mask` fades it out over the bottom 30% as on the hero.
  static func image(t: Double, width w: Int, height h: Int, background: RGB, alpha: Double, mask: Bool, seed: UInt64) -> CGImage {
    let T = clock(t)
    let bl = blobs(T, aspectW: Float(w), aspectH: Float(h))
    let W = Float(w), H = Float(h), M = max(W, H)
    let a = Float(alpha)
    return paintImage(width: w, height: h, seed: seed) { x, y in
      var P: RGB = (0, 0, 0)
      var A: Float = 0
      for b in bl {
        let dx = x - b.x * W, dy = y - b.y * H
        let d = (dx * dx + dy * dy).squareRoot() / (b.r * M)
        if d >= 1 { continue }
        // the canvas gradient is linear in alpha; its stretch and blur round the very centre
        var f = 1 - d
        if d < 0.06 { f = 1 - (0.03 + d * d / 0.12) }
        let al = a * f
        P = (P.0 * (1 - al) + b.c.0 * al, P.1 * (1 - al) + b.c.1 * al, P.2 * (1 - al) + b.c.2 * al)
        A = A * (1 - al) + al
      }
      var m: Float = 1
      if mask { let v = y / H; m = v < 0.7 ? 1 : max(0, 1 - (v - 0.7) / 0.3) }
      return (background.0 * (1 - m * A) + m * P.0, background.1 * (1 - m * A) + m * P.1, background.2 * (1 - m * A) + m * P.2)
    }
  }
}

/// The paper with the soft aurora on it, at a given strength (0 = bare paper).
struct PaperAurora: View {
  let t: Double
  let strength: Double
  var body: some View {
    if strength > 0.002 {
      let img = Aurora.image(t: t, width: 960, height: 540, background: srgb(245, 245, 247), alpha: 0.5 * strength, mask: true,
                             seed: UInt64(t * 1000) &+ 7)
      Image(decorative: img, scale: 0.5).resizable().interpolation(.high).frame(width: Frame.w, height: Frame.h)
    }
  }
}
