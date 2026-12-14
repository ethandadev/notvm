import AppKit
import CoreText
import Metal

// Type: SF Pro (the system font, which picks the Display optical size at these sizes) and SF Mono
// for real commands. A string is laid out once with Core Text, its outlines are rasterised at the
// supersampled size into a coverage mask, and the mask is painted on the GPU.

struct FontSpec: Hashable {
  var size: CGFloat
  var weight: CGFloat
  var tracking: CGFloat
  var mono = false
  var digits = false     // tabular figures, so counters don't jitter

  var font: CTFont {
    let w = NSFont.Weight(rawValue: weight)
    let f: NSFont = mono ? .monospacedSystemFont(ofSize: size, weight: w)
      : digits ? .monospacedDigitSystemFont(ofSize: size, weight: w)
      : .systemFont(ofSize: size, weight: w)
    return f as CTFont
  }
}

/// Outlines of a laid-out string in layout coordinates: the baseline starts at (0, 0), y down.
struct Outline {
  struct Glyph { let path: CGPath; let x: CGFloat; let ink: CGRect }
  let glyphs: [Glyph]
  let advance: CGFloat
  let ink: CGRect
  let capHeight: CGFloat
  var path: CGPath {
    let p = CGMutablePath()
    for g in glyphs { p.addPath(g.path) }
    return p
  }
}

final class TextSprite {
  let tex: MTLTexture
  let rect: CGRect       // layout area covered by the texture
  let ink: CGRect
  let advance: CGFloat
  let capHeight: CGFloat
  init(tex: MTLTexture, rect: CGRect, ink: CGRect, advance: CGFloat, capHeight: CGFloat) {
    self.tex = tex; self.rect = rect; self.ink = ink; self.advance = advance; self.capHeight = capHeight
  }
}

enum Type {
  nonisolated(unsafe) static var outlines: [String: Outline] = [:]
  nonisolated(unsafe) static var sprites: [String: TextSprite] = [:]

  /// Tracking by size, as Apple sets its headlines: tighter the bigger.
  static func tracking(_ size: CGFloat) -> CGFloat {
    size >= 200 ? -0.034 : size >= 90 ? -0.028 : size >= 44 ? -0.02 : -0.008
  }

  static func spec(_ size: CGFloat, _ weight: NSFont.Weight = .bold, tracking t: CGFloat? = nil, mono: Bool = false, digits: Bool = false) -> FontSpec {
    FontSpec(size: size, weight: weight.rawValue, tracking: t ?? (mono ? 0 : tracking(size)), mono: mono, digits: digits)
  }

  static func outline(_ s: String, _ f: FontSpec) -> Outline {
    let key = "\(s)\u{1}\(f.size)\u{1}\(f.weight)\u{1}\(f.tracking)\u{1}\(f.mono)\u{1}\(f.digits)"
    if let o = outlines[key] { return o }
    let font = f.font
    var attrs: [NSAttributedString.Key: Any] = [NSAttributedString.Key(kCTFontAttributeName as String): font,
                                                NSAttributedString.Key(kCTLigatureAttributeName as String): 0]
    if f.tracking != 0 { attrs[NSAttributedString.Key(kCTTrackingAttributeName as String)] = f.tracking * f.size }
    let line = CTLineCreateWithAttributedString(NSAttributedString(string: s, attributes: attrs))
    var glyphs: [Outline.Glyph] = []
    var ink = CGRect.null
    for run in CTLineGetGlyphRuns(line) as! [CTRun] {
      let n = CTRunGetGlyphCount(run)
      var gs = [CGGlyph](repeating: 0, count: n)
      var ps = [CGPoint](repeating: .zero, count: n)
      CTRunGetGlyphs(run, CFRange(location: 0, length: n), &gs)
      CTRunGetPositions(run, CFRange(location: 0, length: n), &ps)
      let runFont = (CTRunGetAttributes(run) as NSDictionary)[kCTFontAttributeName] as! CTFont
      for i in 0..<n {
        var flip = CGAffineTransform(a: 1, b: 0, c: 0, d: -1, tx: ps[i].x, ty: -ps[i].y)
        guard let p = CTFontCreatePathForGlyph(runFont, gs[i], &flip), !p.isEmpty else { continue }
        let b = p.boundingBoxOfPath
        ink = ink.union(b)
        glyphs.append(Outline.Glyph(path: p, x: ps[i].x, ink: b))
      }
    }
    if ink.isNull { ink = .zero }
    let adv = CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil)) - f.tracking * f.size
    let o = Outline(glyphs: glyphs, advance: adv, ink: ink, capHeight: CTFontGetCapHeight(font))
    outlines[key] = o
    return o
  }

  private static func rasterise(_ paths: [CGPath], ink: CGRect, advance: CGFloat, capHeight: CGFloat) -> TextSprite {
    let ss = CGFloat(supersample)
    let pad: CGFloat = 4
    let w = max(1, Int(((ink.width + 2 * pad) * ss).rounded(.up))), h = max(1, Int(((ink.height + 2 * pad) * ss).rounded(.up)))
    let rect = CGRect(x: ink.minX - pad, y: ink.minY - pad, width: CGFloat(w) / ss, height: CGFloat(h) / ss)
    let tex = GPU.shared.mask(width: w, height: h, mipmaps: true) { ctx in
      ctx.scaleBy(x: ss, y: ss)
      // layout is y down, the context y up
      ctx.translateBy(x: -rect.minX, y: rect.maxY)
      ctx.scaleBy(x: 1, y: -1)
      for p in paths { ctx.addPath(p) }
      ctx.fillPath()
    }
    return TextSprite(tex: tex, rect: rect, ink: ink, advance: advance, capHeight: capHeight)
  }

  /// The whole string as one sprite.
  static func sprite(_ s: String, _ f: FontSpec) -> TextSprite {
    let key = "\(s)\u{1}\(f.size)\u{1}\(f.weight)\u{1}\(f.tracking)\u{1}\(f.mono)\u{1}\(f.digits)"
    if let t = sprites[key] { return t }
    let o = outline(s, f)
    let t = rasterise(o.glyphs.map(\.path), ink: o.ink, advance: o.advance, capHeight: o.capHeight)
    sprites[key] = t
    return t
  }

  /// One sprite per visible glyph, all in the string's layout coordinates.
  static func letters(_ s: String, _ f: FontSpec) -> [TextSprite] {
    let o = outline(s, f)
    return o.glyphs.enumerated().map { i, g in
      let key = "\(s)\u{1}\(i)\u{1}\(f.size)\u{1}\(f.weight)\u{1}\(f.tracking)\u{1}\(f.mono)\u{1}\(f.digits)"
      if let t = sprites[key] { return t }
      let t = rasterise([g.path], ink: g.ink, advance: o.advance, capHeight: o.capHeight)
      sprites[key] = t
      return t
    }
  }
}

/// Short form used by the scenes.
func T(_ s: String, _ size: CGFloat, _ weight: NSFont.Weight = .bold, tracking: CGFloat? = nil, mono: Bool = false, digits: Bool = false) -> TextSprite {
  Type.sprite(s, Type.spec(size, weight, tracking: tracking, mono: mono, digits: digits))
}
