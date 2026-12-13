import SwiftUI

// The site's small pieces of UI, drawn as functions of time: the glass caption pill, liquid-glass
// keycaps, the blue and white buttons, and the rim that glass has.

/// The rim the site gives every pane of glass.
struct GlassRim<S: Shape>: View {
  let shape: S
  var dark = false
  var body: some View {
    ZStack {
      InsetShadow(shape: shape, color: .white.opacity(dark ? 0.5 : 0.9), y: 1, blur: 1)
      InsetShadow(shape: shape, color: .white.opacity(dark ? 0.28 : 0.55), y: -1, blur: 1)
      InsetShadow(shape: shape, color: .white.opacity(dark ? 0.14 : 0.35), blur: 14)
    }
  }
}

/// The caption pill (the site's .words p), centred on (x, y). Its text can blur-swap, and its
/// width springs to fit whatever it says.
struct CaptionPill: View {
  let texts: [String]
  let swaps: [Double]
  let t: Double
  let x: CGFloat
  let y: CGFloat
  let enter: Double
  let leave: Double?

  static let style = TStyle(size: 54, weight: 700, tracking: -0.03)

  var body: some View {
    var look = In.caption(t, enter)
    if let leave { look = look.then(Out.caption(t, leave)) }
    let swap = Swap(texts: texts, times: swaps)
    let (oi, oldLook, ni, newLook, wp) = swap.state(t)
    let wOld = CaptionPill.style.width(texts[oi]) + 80
    let wNew = CaptionPill.style.width(texts[ni]) + 80
    let w = oi == ni ? wNew : mixf(wOld, wNew, wp)
    let h: CGFloat = 54 * 1.15 + 40
    let shape = Capsule()
    return Group {
      if look.visible {
        ZStack {
          shape.fill(Color.white.opacity(0.72))
          GlassRim(shape: shape)
          if oi != ni {
            Text(texts[oi]).styled(CaptionPill.style).lineLimit(1).fixedSize().look(oldLook)
          }
          Text(texts[ni]).styled(CaptionPill.style).lineLimit(1).fixedSize().look(oi == ni ? Look() : newLook)
        }
        .frame(width: w, height: h)
        .background(OuterShadow(shape: shape, color: .black.opacity(0.45), y: 12, blur: 34, spread: -18))
        .look(look)
        .centered(x, y)
      }
    }
  }
}

/// A liquid-glass keycap. `press` is 0 at rest and 1 fully down; `glow` is the blue rim.
struct Keycap: View {
  let label: String
  var width: CGFloat = 132
  var height: CGFloat = 132
  var radius: CGFloat = 28
  var glyph: CGFloat = 64
  var press: Double = 0
  var glow: Double = 0
  var highlight: CGFloat? = nil     // 0...1 across

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
    ZStack {
      shape.fill(LinearGradient(colors: [.white.opacity(0.78), .white.opacity(0.52)], startPoint: .top, endPoint: .bottom))
      shape.fill(LinearGradient(colors: [Palette.rgb(154, 91, 255, 0.05), Palette.rgb(47, 155, 255, 0.06)], startPoint: .topLeading, endPoint: .bottomTrailing))
      if let hx = highlight {
        RadialGradient(colors: [.white.opacity(0.55), .white.opacity(0)], center: UnitPoint(x: hx, y: 0.25), startRadius: 0, endRadius: 100)
          .clipShape(shape)
      }
      GlassRim(shape: shape)
      InsetShadow(shape: shape, color: .black.opacity(0.06), y: -3, blur: 6)
      Text(label).font(Typo.font(glyph, 600)).foregroundStyle(Palette.ink)
      if glow > 0.001 {
        shape.strokeBorder(Palette.blue.opacity(0.9 * glow), lineWidth: 2.5)
        InsetShadow(shape: shape, color: Palette.blue.opacity(0.45 * glow), blur: 18)
      }
    }
    .frame(width: width, height: height)
    .background(OuterShadow(shape: shape, color: .black.opacity(0.32 * (1 - 0.4 * press)), y: 16 - 8 * CGFloat(press), blur: 34, spread: -14))
    .background(OuterShadow(shape: shape, color: Palette.blue.opacity(0.35 * glow), blur: 30, spread: -4))
    .scaleEffect(1 - 0.08 * CGFloat(press))
    .offset(y: 5 * CGFloat(press))
  }
}

/// The site's .button: blue (Suspend/Resume) or light (the install pill). Its label can blur-swap.
struct SiteButton: View {
  let labels: [String]
  let swaps: [Double]
  let t: Double
  var light = false
  var style = TStyle(size: 30, weight: 600, color: .white)
  var padH: CGFloat = 56
  var padV: CGFloat = 24
  var press: Double = 0

  var body: some View {
    let swap = Swap(texts: labels, times: swaps)
    let (oi, oldLook, ni, newLook, wp) = swap.state(t)
    let wOld = style.width(labels[oi]) + 2 * padH, wNew = style.width(labels[ni]) + 2 * padH
    let w = oi == ni ? wNew : mixf(wOld, wNew, wp)
    let h = style.size * 1.2 + 2 * padV
    let shape = Capsule()
    return ZStack {
      shape.fill(light ? Color.white : Palette.blue)
      InsetShadow(shape: shape, color: .white.opacity(0.55), y: 1, blur: 1)
      InsetShadow(shape: shape, color: .black.opacity(0.14), y: -2, blur: 4)
      if oi != ni { Text(labels[oi]).styled(style).lineLimit(1).fixedSize().look(oldLook) }
      Text(labels[ni]).styled(style).lineLimit(1).fixedSize().look(oi == ni ? Look() : newLook)
    }
    .frame(width: w, height: h)
    .background(OuterShadow(shape: shape, color: light ? .black.opacity(0.3) : Palette.blue, y: 14, blur: 30, spread: -16))
    .scaleEffect(1 - 0.04 * CGFloat(press))
  }
}

/// A line of text that blur-swaps between versions, centred on x with its baseline at y.
struct SwapLine: View {
  let texts: [String]
  let swaps: [Double]
  let t: Double
  let style: TStyle
  let x: CGFloat
  let baseline: CGFloat
  var body: some View {
    let (oi, oldLook, ni, newLook, _) = Swap(texts: texts, times: swaps).state(t)
    ZStack(alignment: .topLeading) {
      if oi != ni { Line(text: texts[oi], style: style, x: x, baseline: baseline, anchor: .center).look(oldLook) }
      Line(text: texts[ni], style: style, x: x, baseline: baseline, anchor: .center).look(oi == ni ? Look() : newLook)
    }
  }
}
