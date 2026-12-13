import SwiftUI
import AppKit

// Type: SF Pro at any weight (it is a variable font), measured so text can be placed by its
// baseline exactly where the storyboard says.

enum Palette {
  static let paper = Color(red: 245 / 255, green: 245 / 255, blue: 247 / 255)
  static let ink = Color(red: 29 / 255, green: 29 / 255, blue: 31 / 255)
  static let muted = Color(red: 102 / 255, green: 102 / 255, blue: 109 / 255)
  static let lede = Color(red: 60 / 255, green: 60 / 255, blue: 67 / 255)
  static let blue = Color(red: 0, green: 113 / 255, blue: 227 / 255)
  static let rule = Color(red: 236 / 255, green: 236 / 255, blue: 240 / 255)
  static let night = Color(red: 23 / 255, green: 18 / 255, blue: 63 / 255)
  static func rgb(_ r: Double, _ g: Double, _ b: Double, _ a: Double = 1) -> Color { Color(red: r / 255, green: g / 255, blue: b / 255).opacity(a) }
  static func hex(_ v: UInt32, _ a: Double = 1) -> Color { rgb(Double((v >> 16) & 255), Double((v >> 8) & 255), Double(v & 255), a) }
}

struct FontKey: Hashable { let size: CGFloat; let weight: CGFloat; let mono: Bool }

@MainActor enum Typo {
  static var cache: [FontKey: NSFont] = [:]

  static func ns(_ size: CGFloat, _ weight: CGFloat, mono: Bool = false) -> NSFont {
    let key = FontKey(size: size, weight: weight, mono: mono)
    if let f = cache[key] { return f }
    let base = mono ? NSFont.monospacedSystemFont(ofSize: size, weight: .regular) : NSFont.systemFont(ofSize: size)
    let d = base.fontDescriptor.addingAttributes([.variation: [NSNumber(value: 0x77676874): NSNumber(value: Double(weight))]])
    let f = NSFont(descriptor: d, size: size) ?? base
    cache[key] = f
    return f
  }

  static func font(_ size: CGFloat, _ weight: CGFloat, mono: Bool = false) -> Font { Font(ns(size, weight, mono: mono) as CTFont) }
  static func ascent(_ size: CGFloat, _ weight: CGFloat, mono: Bool = false) -> CGFloat { ns(size, weight, mono: mono).ascender }

  static func width(_ text: String, _ size: CGFloat, _ weight: CGFloat, tracking: CGFloat = 0, mono: Bool = false) -> CGFloat {
    let s = NSAttributedString(string: text, attributes: [.font: ns(size, weight, mono: mono), .kern: tracking * size])
    return ceil(s.size().width)
  }
}

/// A text style in CSS terms: px size, weight 100-1000, letter-spacing in em.
struct TStyle {
  var size: CGFloat
  var weight: CGFloat
  var tracking: CGFloat = 0
  var color: Color = Palette.ink
  var mono = false
  var lineHeight: CGFloat = 1.2       // multiple of size, for wrapped text

  @MainActor var font: Font { Typo.font(size, weight, mono: mono) }
  @MainActor var ascent: CGFloat { Typo.ascent(size, weight, mono: mono) }
  @MainActor func width(_ s: String) -> CGFloat { Typo.width(s, size, weight, tracking: tracking, mono: mono) }
}

extension Text {
  @MainActor func styled(_ s: TStyle) -> some View {
    self.font(s.font).tracking(s.tracking * s.size).foregroundStyle(s.color)
  }
}

enum Anchor { case leading, center, trailing
  var alignment: Alignment { switch self { case .leading: .topLeading; case .center: .top; case .trailing: .topTrailing } }
}

/// One line of text whose baseline sits at (x, baseline). `x` is its leading edge, centre or
/// trailing edge depending on the anchor. Place inside a Layer.
struct Line: View {
  let text: String
  let style: TStyle
  let x: CGFloat
  let baseline: CGFloat
  var anchor: Anchor = .leading

  var body: some View {
    Text(text).styled(style).lineLimit(1).fixedSize()
      .frame(width: 0, height: 0, alignment: anchor.alignment)
      .offset(x: x, y: baseline - style.ascent)
  }
}

/// Wrapped text whose first baseline sits at `baseline`, within `width`.
struct Para: View {
  let text: String
  let style: TStyle
  let x: CGFloat
  let baseline: CGFloat
  let width: CGFloat
  var anchor: Anchor = .leading

  var body: some View {
    let extra = max(0, style.lineHeight * style.size - style.size * 1.193)
    Text(text).styled(style).lineSpacing(extra)
      .multilineTextAlignment(anchor == .center ? .center : .leading)
      .frame(width: width, alignment: anchor == .center ? .top : .topLeading)
      .fixedSize(horizontal: false, vertical: true)
      .frame(width: 0, height: 0, alignment: anchor.alignment)
      .offset(x: x + (anchor == .center ? 0 : 0), y: baseline - style.ascent)
  }
}

/// A full-frame layer: its content is laid out from the frame's top-left corner and may overflow.
struct Layer<Content: View>: View {
  @ViewBuilder var content: Content
  var body: some View {
    ZStack(alignment: .topLeading) { content }
      .frame(width: Frame.w, height: Frame.h, alignment: .topLeading)
  }
}

enum Frame {
  static let w: CGFloat = 1920
  static let h: CGFloat = 1080
}

extension View {
  /// Centre this view on a point, inside a Layer.
  func centered(_ x: CGFloat, _ y: CGFloat) -> some View {
    self.fixedSize().frame(width: 0, height: 0).offset(x: x, y: y)
  }
  /// Put this view's top-left corner at a point, inside a Layer.
  func at(_ x: CGFloat, _ y: CGFloat) -> some View {
    self.fixedSize().frame(width: 0, height: 0, alignment: .topLeading).offset(x: x, y: y)
  }
}
