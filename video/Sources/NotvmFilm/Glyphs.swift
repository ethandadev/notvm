import SwiftUI
import AppKit
import CoreText

// Type as shapes. Every word in the reel is laid out once with Core Text (kerning included) and
// turned into glyph outlines, so each letter can be moved, tilted, squashed, cut or morphed on
// its own. Outlines are kept at a reference size of 1000 and scaled when drawn.

enum TF: Hashable {
  case compressed(Double)      // SF Pro, compressed width, weight 100...1000 (900 heavy, 1000 black)
  case condensed(Double)
  case pro(Double)             // SF Pro, standard width
  case serif(Double)           // New York
  case serifItalic(Double)
  case mono(Double)            // SF Mono
}

enum Fonts {
  nonisolated(unsafe) static var cache: [TF: CTFont] = [:]
  static let refSize: CGFloat = 1000

  static func ct(_ face: TF) -> CTFont {
    if let f = cache[face] { return f }
    let s = refSize
    let f: NSFont
    switch face {
    case .compressed(let w): f = sized(NSFont.systemFont(ofSize: s, weight: weightOf(w), width: .compressed), w)
    case .condensed(let w): f = sized(NSFont.systemFont(ofSize: s, weight: weightOf(w), width: .condensed), w)
    case .pro(let w): f = sized(NSFont.systemFont(ofSize: s, weight: weightOf(w)), w)
    case .serif(let w):
      let d = NSFont.systemFont(ofSize: s).fontDescriptor.withDesign(.serif)!
      f = sized(NSFont(descriptor: d, size: s)!, w)
    case .serifItalic(let w):
      let d = NSFont.systemFont(ofSize: s).fontDescriptor.withDesign(.serif)!.withSymbolicTraits(.italic)
      f = sized(NSFont(descriptor: d, size: s)!, w)
    case .mono(let w): f = sized(NSFont.monospacedSystemFont(ofSize: s, weight: weightOf(w)), w)
    }
    cache[face] = f as CTFont
    return f as CTFont
  }

  static func weightOf(_ w: Double) -> NSFont.Weight {
    switch w {
    case ..<150: return .ultraLight
    case ..<250: return .thin
    case ..<350: return .light
    case ..<450: return .regular
    case ..<550: return .medium
    case ..<650: return .semibold
    case ..<750: return .bold
    case ..<850: return .heavy
    default: return .black
    }
  }

  /// Sets the weight axis exactly (the system fonts are variable).
  static func sized(_ f: NSFont, _ w: Double) -> NSFont {
    let d = f.fontDescriptor.addingAttributes([.variation: [NSNumber(value: 0x77676874): NSNumber(value: w)]])
    return NSFont(descriptor: d, size: f.pointSize) ?? f
  }
}

/// One glyph of a laid-out word, in reference units (size 1000), baseline at y = 0, y down.
struct Glyph {
  let path: Path
  let x: CGFloat          // pen position
  let advance: CGFloat
  let bounds: CGRect      // of the outline
  let char: Character
}

/// A laid-out word.
struct Word {
  let glyphs: [Glyph]
  let width: CGFloat      // total advance
  let ascent: CGFloat
  let descent: CGFloat
  let capHeight: CGFloat
  let xHeight: CGFloat
  var bounds: CGRect {
    glyphs.reduce(CGRect.null) { $0.union($1.bounds.offsetBy(dx: $1.x, dy: 0)) }
  }
}

enum Words {
  struct Key: Hashable { let face: TF; let text: String; let tracking: CGFloat }
  nonisolated(unsafe) static var cache: [Key: Word] = [:]

  /// Lays out `text` in `face`; `tracking` is in em.
  static func get(_ text: String, _ face: TF, tracking: CGFloat = 0) -> Word {
    let key = Key(face: face, text: text, tracking: tracking)
    if let w = cache[key] { return w }
    let font = Fonts.ct(face)
    var attrs: [NSAttributedString.Key: Any] = [.font: font, .ligature: 0]
    if tracking != 0 { attrs[.kern] = tracking * Fonts.refSize }
    let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attrs))
    var glyphs: [Glyph] = []
    let chars = Array(text)
    let flip = CGAffineTransform(scaleX: 1, y: -1)
    for run in CTLineGetGlyphRuns(line) as! [CTRun] {
      let n = CTRunGetGlyphCount(run)
      var gs = [CGGlyph](repeating: 0, count: n)
      var ps = [CGPoint](repeating: .zero, count: n)
      var adv = [CGSize](repeating: .zero, count: n)
      var idx = [CFIndex](repeating: 0, count: n)
      CTRunGetGlyphs(run, CFRange(location: 0, length: n), &gs)
      CTRunGetPositions(run, CFRange(location: 0, length: n), &ps)
      CTRunGetAdvances(run, CFRange(location: 0, length: n), &adv)
      CTRunGetStringIndices(run, CFRange(location: 0, length: n), &idx)
      let attrsRun = CTRunGetAttributes(run) as NSDictionary
      let runFont = attrsRun[kCTFontAttributeName] as! CTFont
      for i in 0..<n {
        var p = Path()
        if let cg = CTFontCreatePathForGlyph(runFont, gs[i], nil) {
          var m = flip
          if let fl = cg.copy(using: &m) { p = Path(fl) }
        }
        let utf16 = Array(text.utf16)
        let ci = idx[i] < utf16.count ? charAt(utf16, idx[i]) : " "
        glyphs.append(Glyph(path: p, x: ps[i].x, advance: adv[i].width, bounds: p.isEmpty ? CGRect(x: 0, y: 0, width: adv[i].width, height: 0) : p.boundingRect, char: ci.first ?? " "))
      }
    }
    _ = chars
    let w = Word(glyphs: glyphs, width: CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil)),
                 ascent: CTFontGetAscent(font), descent: CTFontGetDescent(font),
                 capHeight: CTFontGetCapHeight(font), xHeight: CTFontGetXHeight(font))
    cache[key] = w
    return w
  }
}

/// The character starting at a UTF-16 offset (surrogate pairs included).
func charAt(_ u: [UInt16], _ i: Int) -> String {
  let end = (i + 1 < u.count && Unicode.UTF16.isLeadSurrogate(u[i])) ? i + 2 : i + 1
  return String(decoding: u[i..<min(end, u.count)], as: Unicode.UTF16.self)
}


// MARK: - Drawing words

/// How one letter is displaced from where the layout put it. Rotation, skew and scale act about
/// the letter's pivot (the middle of its outline by default, or its baseline for squash).
struct LetterXf {
  var dx: CGFloat = 0
  var dy: CGFloat = 0
  var rot: Double = 0          // degrees
  var sx: CGFloat = 1
  var sy: CGFloat = 1
  var skew: Double = 0         // degrees, positive leans the top right
  var opacity: Double = 1
  var color: Color? = nil
  var pivotY: CGFloat = 0.5    // 0 top of the outline ... 1 baseline
  var hidden = false
  static let identity = LetterXf()
}

enum WordAnchor { case left, center, right }

extension GraphicsContext {
  /// Draws a word with its baseline at `origin.y`; `origin.x` is its left edge, centre or right
  /// edge. `size` is the type size in px. `xf` displaces each letter.
  func word(_ w: Word, size: CGFloat, at origin: CGPoint, anchor: WordAnchor = .center, color: Color,
            xf: ((Int, Glyph) -> LetterXf)? = nil) {
    let k = size / Fonts.refSize
    let x0: CGFloat
    switch anchor {
    case .left: x0 = origin.x
    case .center: x0 = origin.x - w.width * k / 2
    case .right: x0 = origin.x - w.width * k
    }
    for (i, g) in w.glyphs.enumerated() where !g.path.isEmpty {
      let l = xf?(i, g) ?? .identity
      if l.hidden || l.opacity <= 0.001 { continue }
      var c = self
      let px = g.bounds.midX
      let py = g.bounds.minY + (0 - g.bounds.minY) * l.pivotY  // between top of outline and baseline
      c.translateBy(x: x0 + (g.x + px) * k + l.dx, y: origin.y + py * k + l.dy)
      if l.rot != 0 { c.rotate(by: .degrees(l.rot)) }
      if l.skew != 0 { c.concatenate(CGAffineTransform(a: 1, b: 0, c: -tan(l.skew * .pi / 180), d: 1, tx: 0, ty: 0)) }
      c.scaleBy(x: l.sx * k, y: l.sy * k)
      c.translateBy(x: -px, y: -py)
      if l.opacity < 1 { c.opacity = l.opacity }
      c.fill(g.path, with: .color(l.color ?? color))
    }
  }

  /// Where letter i's pivot sits on the frame for a word drawn like `word(...)` (no displacement).
  static func letterCenter(_ w: Word, _ i: Int, size: CGFloat, at origin: CGPoint, anchor: WordAnchor = .center) -> CGPoint {
    let k = size / Fonts.refSize
    let x0: CGFloat
    switch anchor {
    case .left: x0 = origin.x
    case .center: x0 = origin.x - w.width * k / 2
    case .right: x0 = origin.x - w.width * k
    }
    let g = w.glyphs[i]
    return CGPoint(x: x0 + (g.x + g.bounds.midX) * k, y: origin.y + g.bounds.midY * k)
  }
}

/// A word's letters as one path at a size, baseline at origin, for clipping and cutting.
func wordPath(_ w: Word, size: CGFloat, at origin: CGPoint, anchor: WordAnchor = .center) -> Path {
  let k = size / Fonts.refSize
  let x0: CGFloat
  switch anchor {
  case .left: x0 = origin.x
  case .center: x0 = origin.x - w.width * k / 2
  case .right: x0 = origin.x - w.width * k
  }
  var p = Path()
  for g in w.glyphs {
    p.addPath(g.path, transform: CGAffineTransform(a: k, b: 0, c: 0, d: k, tx: x0 + g.x * k, ty: origin.y))
  }
  return p
}
