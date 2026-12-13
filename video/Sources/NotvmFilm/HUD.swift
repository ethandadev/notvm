import SwiftUI

// The reel's ground. notvm's own look: paper with a soft aurora of pink, purple, blue and coral
// drifting through it (the glows of the site's hero and the app's welcome), solid blue only as an
// accent on a cut, ink for the one "truth" panel, indigo for the closing one. Nothing here is a
// HUD: the only words that sit outside the pictures are small honest captions on a pane of glass.

/// The time of the frame being drawn (set once per frame by the renderer), so the aurora drifts.
nonisolated(unsafe) var gT = 0.0

enum FieldArt {
  nonisolated(unsafe) static var images: [Field: CGImage] = [:]

  static func prepare() {
    for f in [Field.bluePop, .black] { images[f] = paint(f) }
  }

  static func paint(_ f: Field) -> CGImage {
    let w = 1920, h = 1080
    let base = f.rgb
    let lift: Float = f == .black ? 0 : 0.07
    let dark: Float = f == .black ? 0 : 0.12
    let white: RGB = (1, 1, 1), black: RGB = (0, 0, 0)
    return paintImage(width: w, height: h, seed: UInt64(17 + f.rawValue)) { x, y in
      let u = (x / Float(w) - 0.5) * 1.0, v = (y / Float(h) - 0.46) * 1.25
      let r = sqrt(u * u + v * v) / 0.72
      let c = lerp3(base, white, lift * (1 - smooth(0, 1, r)))
      return lerp3(c, black, dark * smooth(0.35, 1.25, r))
    }
  }
}

enum Aurora {
  struct Blob { let c: RGB; let x: Double; let y: Double; let r: Double; let a: Double }
  static let blue = srgb(0, 113, 227), pink = srgb(255, 95, 162), purple = srgb(154, 91, 255), coral = srgb(255, 122, 89)

  static func blobs(_ f: Field) -> [Blob] {
    switch f {
    case .paper:
      return [Blob(c: blue, x: 0.10, y: 0.12, r: 820, a: 0.40), Blob(c: pink, x: 0.90, y: 0.10, r: 860, a: 0.38),
              Blob(c: purple, x: 0.58, y: 1.08, r: 760, a: 0.22), Blob(c: coral, x: 0.02, y: 1.0, r: 560, a: 0.16)]
    case .blue:
      return [Blob(c: blue, x: 0.30, y: 0.40, r: 1050, a: 0.58), Blob(c: purple, x: 0.92, y: 0.08, r: 760, a: 0.34),
              Blob(c: pink, x: 0.72, y: 1.02, r: 640, a: 0.24)]
    case .coral:
      return [Blob(c: coral, x: 0.55, y: 0.50, r: 1080, a: 0.55), Blob(c: pink, x: 0.08, y: 0.10, r: 760, a: 0.38),
              Blob(c: blue, x: 0.96, y: 0.96, r: 700, a: 0.22)]
    case .purple:
      return [Blob(c: purple, x: 0.50, y: 0.45, r: 1080, a: 0.50), Blob(c: blue, x: 0.04, y: 0.92, r: 760, a: 0.36),
              Blob(c: pink, x: 0.96, y: 0.08, r: 700, a: 0.34)]
    case .pink:
      return [Blob(c: pink, x: 0.50, y: 0.50, r: 1080, a: 0.50), Blob(c: purple, x: 0.04, y: 0.10, r: 760, a: 0.32),
              Blob(c: coral, x: 0.96, y: 0.96, r: 680, a: 0.32)]
    case .ink:
      return [Blob(c: blue, x: 0.14, y: 0.14, r: 860, a: 0.26), Blob(c: purple, x: 0.86, y: 0.22, r: 760, a: 0.24),
              Blob(c: pink, x: 0.50, y: 1.10, r: 760, a: 0.16)]
    case .indigo:
      return [Blob(c: blue, x: 0.18, y: 0.18, r: 980, a: 0.60), Blob(c: pink, x: 0.88, y: 0.14, r: 860, a: 0.42),
              Blob(c: purple, x: 0.60, y: 1.02, r: 900, a: 0.48), Blob(c: coral, x: 0.04, y: 1.02, r: 560, a: 0.20)]
    default: return []
    }
  }

  static func base(_ f: Field) -> Color {
    switch f {
    case .ink: return K.ink
    case .indigo: return Color(red: 23 / 255, green: 18 / 255, blue: 63 / 255)
    default: return K.paper
    }
  }
}

extension GraphicsContext {
  /// A full-bleed field in frame coordinates (draw before applying the camera). The aurora of
  /// the field drifts on its own clock; `breathe` is kept for the callers that still pass it.
  func field(_ f: Field, breathe: Double = 0, rect: CGRect = CGRect(x: 0, y: 0, width: 1920, height: 1080)) {
    if f == .bluePop || f == .black {
      guard let img = FieldArt.images[f] else { fill(Path(rect), with: .color(f.color)); return }
      var c = self
      c.clip(to: Path(rect))
      c.draw(Image(decorative: img, scale: 1), in: CGRect(x: -2, y: -2, width: 1924, height: 1084))
      return
    }
    var c = self
    c.clip(to: Path(rect))
    c.fill(Path(CGRect(x: -4, y: -4, width: 1928, height: 1088)), with: .color(Aurora.base(f)))
    let t = gT
    let tau = 2 * Double.pi
    for (i, b) in Aurora.blobs(f).enumerated() {
      let ph = Double(i) * 1.7 + Double(f.rawValue)
      let cx = 1920 * (b.x + 0.07 * sin(tau * (0.055 * t + ph * 0.13) + ph) + 0.03 * sin(tau * 0.13 * t + ph * 2))
      let cy = 1080 * (b.y + 0.09 * cos(tau * (0.047 * t + ph * 0.11) + ph * 1.3) + 0.03 * cos(tau * 0.11 * t + ph))
      let r = b.r * (1 + 0.06 * sin(tau * 0.09 * t + ph * 2.1) + 0.02 * kickEnv(t, decay: 9))
      let col = Color(red: Double(b.c.0), green: Double(b.c.1), blue: Double(b.c.2))
      var stops: [Gradient.Stop] = []
      let n = 8
      for k in 0...n {
        let u = Double(k) / Double(n)
        let fall = pow(1 - u, 2.2)           // an easy falloff, so the glow has no visible rim
        stops.append(.init(color: col.opacity(b.a * fall), location: u))
      }
      c.fill(Path(ellipseIn: CGRect(x: cx - r, y: cy - r, width: 2 * r, height: 2 * r)),
             with: .radialGradient(Gradient(stops: stops), center: CGPoint(x: cx, y: cy), startRadius: 0, endRadius: r))
    }
  }

  /// A pane of frosted glass: soft shadow, a bright rim, white at `opacity`.
  func glass(_ shape: Path, opacity: Double = 0.78, shadow: Double = 1, tint: Color = .white) {
    var s = self
    s.addFilter(.shadow(color: .black.opacity(0.10 * shadow), radius: 30 * CGFloat(shadow), x: 0, y: 14 * CGFloat(shadow)))
    s.fill(shape, with: .color(tint.opacity(opacity)))
    var r = self
    r.clip(to: shape)
    r.stroke(shape, Color.white.opacity(0.95), 3)
    var low = self
    low.clip(to: shape)
    low.stroke(shape.offsetBy(dx: 0, dy: -1.5), Color.white.opacity(0.35), 2)
  }
}

/// Small honest captions on a pane of glass (what a number is a number of), the film's only
/// text outside the pictures besides the words themselves.
let captionList: [(String, Double, Double)] = [
  ("text-mode Linux", 9.55, 11.0),
  ("idle machine", 19.05, 21.0),
  ("disk read, GB/s", 28.6, 30.0),
  ("4K reads", 30.05, 31.5),
  ("M3 Max, same Linux", 31.55, 32.5),
  ("efficiency cores", 32.6, 33.6),
]

struct Captions: View {
  let t: Double
  let dark: Bool

  var body: some View {
    Canvas { ctx, _ in
      for f in captionList where t >= f.1 && t < f.2 {
        let o = E.expoOut(prog(t, f.1, 0.22)) * (1 - E.expoIn(prog(t, f.2 - 0.14, 0.14)))
        let w = Words.get(f.0, .pro(600))
        let size: CGFloat = 26
        let tw = w.width * size / Fonts.refSize
        let rect = CGRect(x: 960 - tw / 2 - 26, y: 962 + CGFloat(1 - o) * 30, width: tw + 52, height: 54)
        var c = ctx
        c.opacity = o
        c.glass(Path(roundedRect: rect, cornerRadius: 27, style: .continuous), opacity: dark ? 0.16 : 0.62, shadow: 0.5, tint: dark ? .white : .white)
        c.word(w, size: size, at: CGPoint(x: rect.midX, y: rect.midY + size * 0.34), anchor: .center, color: dark ? K.paper : K.ink)
      }
    }
    .frame(width: 1920, height: 1080)
  }
}

extension GraphicsContext {
  /// A picture filling the frame (aspect fill), enlarged and drifting with the camera so it moves
  /// like a far layer; blurred and veiled in white when it only sits behind something.
  func backdrop(_ img: CGImage, cam: Cam, scale: CGFloat = 1.25, blur: CGFloat = 0, veil: Double = 0, dy: CGFloat = 0) {
    var c = self
    let iw = CGFloat(img.width), ih = CGFloat(img.height)
    let k = max(1920 / iw, 1080 / ih) * scale
    let w = iw * k, h = ih * k
    if blur > 0 { c.addFilter(.blur(radius: blur)) }
    c.translateBy(x: cam.x * 0.5, y: cam.y * 0.5 + dy)
    c.rotate(deg: cam.rot * 0.6, about: CGPoint(x: 960, y: 540))
    c.draw(Image(decorative: img, scale: 1), in: CGRect(x: 960 - w / 2, y: 540 - h / 2, width: w, height: h))
    if veil > 0 { self.fill(Path(CGRect(x: -10, y: -10, width: 1940, height: 1100)), K.paper.opacity(veil)) }
  }
}
