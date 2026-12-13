import SwiftUI

// The flat colour fields (painted once in floating point with dither, so their radial lift never
// bands) and the HUD chrome around the frame: corner brackets, the reel's name, a timecode, a
// split-flap chapter label with a footnote, the format, and a ruler with a playhead.

enum FieldArt {
  nonisolated(unsafe) static var images: [Field: CGImage] = [:]

  static func prepare() {
    for f in Field.allCases { images[f] = paint(f) }
  }

  static func paint(_ f: Field) -> CGImage {
    let w = 1920, h = 1080
    let base = f.rgb
    let lift: Float = f == .black ? 0 : (f == .paper ? 0.035 : 0.07)
    let dark: Float = f == .black ? 0 : (f == .ink ? 0.25 : (f == .paper ? 0.05 : 0.12))
    let white: RGB = (1, 1, 1), black: RGB = (0, 0, 0)
    return paintImage(width: w, height: h, seed: UInt64(17 + f.rawValue)) { x, y in
      let u = (x / Float(w) - 0.5) * 1.0, v = (y / Float(h) - 0.46) * 1.25
      let r = sqrt(u * u + v * v) / 0.72
      let c = lerp3(base, white, lift * (1 - smooth(0, 1, r)))
      return lerp3(c, black, dark * smooth(0.35, 1.25, r))
    }
  }
}

extension GraphicsContext {
  /// A full-bleed field in frame coordinates (draw before applying the camera).
  func field(_ f: Field, breathe: Double = 0, rect: CGRect = CGRect(x: 0, y: 0, width: 1920, height: 1080)) {
    guard let img = FieldArt.images[f] else { fill(Path(rect), with: .color(f.color)); return }
    let s = CGFloat(1 + 0.03 * breathe)
    let fr = CGRect(x: 960 - 960 * s - 2, y: 540 - 540 * s - 2, width: 1920 * s + 4, height: 1080 * s + 4)
    var c = self
    c.clip(to: Path(rect))
    c.draw(Image(decorative: img, scale: 1), in: fr)
  }
}

// MARK: - HUD

struct Chapter {
  let label: String
  let start: Double
}

let chapters: [Chapter] = [
  Chapter(label: "00 / IGNITION", start: 0),
  Chapter(label: "01 / DISGUISE", start: 4.0),
  Chapter(label: "02 / TWO WORLDS", start: 11.0),
  Chapter(label: "03 / SUSPEND", start: 17.0),
  Chapter(label: "04 / SNAPSHOT", start: 22.5),
  Chapter(label: "05 / SPEED", start: 28.5),
  Chapter(label: "06 / DASHBOARD", start: 34.5),
  Chapter(label: "07 / NOTVM", start: 39.5),
]

func chapterIndex(_ t: Double) -> Int {
  var i = 0
  for (k, c) in chapters.enumerated() where t >= c.start { i = k }
  return i
}

/// Footnotes that sit beside the chapter label: (text, from, to).
let footnotes: [(String, Double, Double)] = [
  ("TEXT-MODE LINUX", 9.55, 11.0),
  ("IDLE MACHINE, M3 MAX", 19.05, 21.0),
  ("DISK READ, GB/S", 28.6, 30.0),
  ("4 KIB READS, ONE AT A TIME", 30.05, 31.5),
  ("M3 MAX / SAME LINUX", 31.55, 32.5),
  ("EFFICIENCY CORES", 32.6, 33.6),
]

/// The time the timecode shows: it freezes while the machine is suspended and runs backwards
/// while the snapshot rewinds.
func timecode(_ t: Double) -> Double {
  if t >= 18.0 && t < 19.0 { return 18.0 }
  if t >= 25.0 && t < 25.3 { return 25.0 - 1.5 * E.quartInOut(prog(t, 25.0, 0.3)) }
  if t >= 25.3 && t < 25.5 { return 23.5 }
  if t >= 25.5 { return t - 2.0 }
  return t
}

let hudStyleSize: CGFloat = 13

struct HUD: View {
  let t: Double
  let fieldAt: (CGPoint) -> Field

  var body: some View {
    Canvas { ctx, size in
      draw(ctx)
    }
    .frame(width: 1920, height: 1080)
  }

  func text(_ ctx: GraphicsContext, _ s: String, x: CGFloat, y: CGFloat, anchor: WordAnchor, color: Color, opacity: Double = 0.72) {
    let w = Words.get(s, .mono(500), tracking: 0.2)
    var c = ctx
    c.opacity = opacity
    // vertically centre the caps on y
    c.word(w, size: hudStyleSize, at: CGPoint(x: x, y: y + hudStyleSize * 0.36), anchor: anchor, color: color)
  }

  func draw(_ ctx: GraphicsContext) {
    let m: CGFloat = 40
    let arm: CGFloat = 26
    // brackets snap in from beyond the corners, and close in on the last beat
    let snap = 1 - E.expoOut(prog(t, 0.06, 0.3))
    let close = E.expoOut(prog(t, 45.5, 0.35)) * 12
    let off = CGFloat(140 * snap) - CGFloat(close)
    let corners: [(CGPoint, CGFloat, CGFloat)] = [
      (CGPoint(x: m - off, y: m - off), 1, 1), (CGPoint(x: 1920 - m + off, y: m - off), -1, 1),
      (CGPoint(x: m - off, y: 1080 - m + off), 1, -1), (CGPoint(x: 1920 - m + off, y: 1080 - m + off), -1, -1),
    ]
    for (p, sx, sy) in corners {
      let col = fieldAt(CGPoint(x: p.x + 40 * sx, y: p.y + 40 * sy)).hud
      var path = Path()
      path.move(to: CGPoint(x: p.x + arm * sx, y: p.y))
      path.addLine(to: p)
      path.addLine(to: CGPoint(x: p.x, y: p.y + arm * sy * 0.62))
      var c = ctx
      c.opacity = 0.8
      c.stroke(path, with: .color(col), style: StrokeStyle(lineWidth: 1.5, lineCap: .square, lineJoin: .miter))
    }
    let textIn = E.expoOut(prog(t, 0.15, 0.4))
    if textIn > 0 {
      let tl = fieldAt(CGPoint(x: 200, y: 40)).hud
      text(ctx, "NOTVM / NOT A VM 2026", x: 80 - 20 * CGFloat(1 - textIn), y: m, anchor: .left, color: tl, opacity: 0.72 * textIn)
      // timecode
      let tc = timecode(t)
      let frames = Int((tc * 60).rounded(.down))
      let ss = frames / 60, ff = frames % 60
      var blink = 1.0
      if t >= 18.0 && t < 19.0 { blink = beatPhase(t).1 < 0.3 ? 0.15 : 1 }
      let tr = fieldAt(CGPoint(x: 1760, y: 40)).hud
      text(ctx, String(format: "TC 00:00:%02d:%02d", ss, ff), x: 1840 + 20 * CGFloat(1 - textIn), y: m, anchor: .right, color: tr, opacity: 0.72 * textIn * blink)
      // format
      let br = fieldAt(CGPoint(x: 1760, y: 1040)).hud
      text(ctx, "1920 X 1080 / 60 FPS", x: 1840 + 20 * CGFloat(1 - textIn), y: 1080 - m, anchor: .right, color: br, opacity: 0.72 * textIn)
      // chapter label, split-flap
      let bl = fieldAt(CGPoint(x: 200, y: 1040)).hud
      let ci = chapterIndex(t)
      let ch = chapters[ci]
      let label = flap(ch.label, start: ch.start + (ci == 0 ? 0.12 : 0), t: t)
      text(ctx, label, x: 80 - 20 * CGFloat(1 - textIn), y: 1080 - m, anchor: .left, color: bl, opacity: 0.72 * textIn)
      // footnote beside it
      for f in footnotes where t >= f.1 && t < f.2 {
        let w = Words.get(label, .mono(500), tracking: 0.2).width * hudStyleSize / Fonts.refSize
        let o = E.expoOut(prog(t, f.1, 0.2)) * (1 - E.expoIn(prog(t, f.2 - 0.12, 0.12)))
        let shown = String(f.0.prefix(Int(Double(f.0.count) * clamp01((t - f.1) / 0.18))))
        var c = ctx
        c.opacity = o
        let x0 = 80 + w + 18
        c.fill(Path(CGRect(x: x0, y: 1080 - m - 0.75, width: 14, height: 1.5)), with: .color(bl.opacity(0.6)))
        text(c, shown, x: x0 + 24, y: 1080 - m, anchor: .left, color: bl, opacity: 0.72)
      }
      // ruler
      drawRuler(ctx, y: 1080 - m - 26, x0: 80, x1: 1840)
    }
  }

  /// The chapter label flips through letters before it lands, left to right.
  func flap(_ s: String, start: Double, t: Double) -> String {
    let glyphs = Array("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789/")
    let chars = Array(s)
    var out = ""
    let tick = Int(((t - start) * 40).rounded(.down))
    for (i, ch) in chars.enumerated() {
      let lock = start + 0.06 + 0.028 * Double(i)
      if t >= lock || ch == " " { out.append(ch) } else if t < start + 0.02 * Double(i) {
        out.append(" ")
      } else {
        out.append(glyphs[Int(hash01(i, tick, 7) * Double(glyphs.count))])
      }
    }
    return out
  }

  func drawRuler(_ ctx: GraphicsContext, y: CGFloat, x0: CGFloat, x1: CGFloat) {
    let draw = E.expoOut(prog(t, 0.1, 0.9))
    let xEnd = x0 + (x1 - x0) * CGFloat(draw)
    // colour per segment: sample the field under its middle and both ends
    let left = fieldAt(CGPoint(x: x0 + 100, y: y)).hud, right = fieldAt(CGPoint(x: x1 - 100, y: y)).hud
    let mid = fieldAt(CGPoint(x: (x0 + x1) / 2, y: y)).hud
    let split = left != right
    func colorAt(_ x: CGFloat) -> Color { split ? (x < (x0 + x1) / 2 ? left : right) : mid }
    var c = ctx
    c.opacity = 0.42
    // the line
    if split {
      c.fill(Path(CGRect(x: x0, y: y - 0.5, width: max(0, min(xEnd, 960) - x0), height: 1)), with: .color(left))
      if xEnd > 960 { c.fill(Path(CGRect(x: 960, y: y - 0.5, width: xEnd - 960, height: 1)), with: .color(right)) }
    } else {
      c.fill(Path(CGRect(x: x0, y: y - 0.5, width: xEnd - x0, height: 1)), with: .color(mid))
    }
    // a tick per beat, taller per bar
    let beats = Int(filmLength / beat)
    for b in 0...beats {
      let x = x0 + (x1 - x0) * CGFloat(Double(b) / Double(beats))
      if x > xEnd { break }
      let major = b % 4 == 0
      let h: CGFloat = major ? 7 : 3
      var cc = ctx
      cc.opacity = major ? 0.55 : 0.3
      cc.fill(Path(CGRect(x: x - 0.5, y: y - h, width: 1, height: h)), with: .color(colorAt(x)))
    }
    // progress and the playhead
    let p = clamp01(t / filmLength)
    let xp = x0 + (x1 - x0) * CGFloat(p)
    var pc = ctx
    pc.opacity = 0.8
    pc.fill(Path(CGRect(x: x0, y: y - 1, width: max(0, min(xp, xEnd) - x0), height: 2)), with: .color(colorAt(x0)))
    if draw > 0.9 {
      var tri = Path()
      tri.move(to: CGPoint(x: xp - 4, y: y - 9)); tri.addLine(to: CGPoint(x: xp + 4, y: y - 9)); tri.addLine(to: CGPoint(x: xp, y: y - 3)); tri.closeSubpath()
      pc.fill(tri, with: .color(colorAt(xp)))
    }
  }
}
