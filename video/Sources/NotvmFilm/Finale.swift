import SwiftUI

// The closing panel: the night-indigo .finale that grows out of the laptop's screen, the strong
// aurora inside it, and the dark pane of glass with the headline and the install line.

enum FinaleData {
  static let inset = CGRect(x: 24, y: 24, width: 1920 - 48, height: 1080 - 48)
  static let pane = CGRect(x: 400, y: 480, width: 1120, height: 420)
}

/// How far the panel has faded back to paper at the very end (1 = gone).
func finaleGone(_ t: Double) -> Double { span(t, 68.75, 69.6875) }

struct FinalePanel: View {
  let t: Double
  let screenRect: CGRect

  var body: some View {
    let g = ease(t, 57.5, 0.9375)
    let target = FinaleData.inset
    let r = CGRect(x: mixf(screenRect.minX, target.minX, g), y: mixf(screenRect.minY, target.minY, g),
                   width: mixf(screenRect.width, target.width, g), height: mixf(screenRect.height, target.height, g))
    let radius = mixf(8, 36, g)
    let shape = RectAt(r: r, radius: radius)
    let auroraIn = ease(t, 57.5, 1.25)
    let gone = finaleGone(t)
    return ZStack(alignment: .topLeading) {
      Palette.night
      if auroraIn > 0.001 {
        let img = Aurora.image(t: t + 3.7, width: 936, height: 516, background: srgb(23, 18, 63), alpha: 0.85, mask: false,
                               seed: UInt64(t * 1000) &+ 99)
        Image(decorative: img, scale: 0.5).resizable().interpolation(.high)
          .frame(width: target.width, height: target.height)
          .offset(x: target.minX, y: target.minY)
          .opacity(auroraIn)
      }
    }
    .frame(width: Frame.w, height: Frame.h, alignment: .topLeading)
    .clipShape(shape)
    .opacity(1 - gone)
  }
}

/// The dark liquid-glass pane and what is written on it.
struct FinalePane: View {
  let t: Double

  var body: some View {
    let p = FinaleData.pane
    let shape = RoundedRectangle(cornerRadius: 44, style: .continuous)
    let arrive = In.arrive(t, 58.75)
    let out = Out.fade(t, 68.4, duration: 0.6, distance: 0, blur: 12)
    // highlight: one slow pass, then a quicker sweep on the final chord
    let h1 = prog(t, 58.75, 4.0), h2 = prog(t, 65.0, 0.9)
    var hx: CGFloat? = nil
    var ha = 0.38
    if t >= 58.75 && t < 62.75 { hx = -0.2 + 1.4 * CGFloat(Ease.ease(h1)); ha = 0.38 * sin(.pi * h1) }
    if t >= 65.0 && t < 65.9 { hx = -0.2 + 1.4 * CGFloat(Ease.ease(h2)); ha = 0.38 * sin(.pi * h2) }
    let breathe = t >= 65.0 ? 1 + 0.015 * sin(.pi * clamp01(Ease.spring(prog(t, 65.0, 1.2)))) : 1
    return Group {
      if arrive.visible && out.visible {
        ZStack {
          // what is behind the glass, frosted
          ZStack {
            shape.fill(Palette.rgb(20, 20, 30, 0.34))
            if let hx {
              RadialGradient(colors: [.white.opacity(ha), .white.opacity(0)], center: UnitPoint(x: hx, y: 0.3), startRadius: 0, endRadius: 360 * 0.65)
                .clipShape(shape)
            }
            GlassRim(shape: shape, dark: true)
          }
          .frame(width: p.width, height: p.height)
          .background(OuterShadow(shape: shape, color: .black.opacity(0.45), y: 12, blur: 34, spread: -18))
        }
        .scaleEffect(CGFloat(breathe))
        .look(arrive.then(out))
        .at(p.minX, p.minY)
      }
    }
  }
}

/// Behind the pane, the backdrop it frosts: the aurora, blurred and saturated, clipped to the pane.
struct PaneBackdrop: View {
  let t: Double
  var body: some View {
    let p = FinaleData.pane
    let arrive = In.arrive(t, 58.75)
    let out = Out.fade(t, 68.4, duration: 0.6, distance: 0, blur: 12)
    let o = arrive.opacity * out.opacity
    return Group {
      if o > 0.001 {
        let img = Aurora.image(t: t + 3.7, width: 234, height: 129, background: srgb(23, 18, 63), alpha: 0.85, mask: false, seed: 5)
        Image(decorative: img, scale: 0.125).resizable().interpolation(.high)
          .frame(width: FinaleData.inset.width, height: FinaleData.inset.height)
          .saturation(1.7)
          .blur(radius: 10)
          .offset(x: FinaleData.inset.minX - p.minX, y: FinaleData.inset.minY - p.minY + arrive.dy)
          .frame(width: p.width, height: p.height, alignment: .topLeading)
          .clipShape(RoundedRectangle(cornerRadius: 44, style: .continuous))
          .opacity(o * 0.55)
          .at(p.minX, p.minY + arrive.dy)
      }
    }
  }
}

struct FinaleWords: View {
  let t: Double
  var body: some View {
    let head = TStyle(size: 112, weight: 720, tracking: -0.04, color: .white)
    let out = { (k: Int) -> Look in Out.fade(t, 67.5 + 0.1 * Double(k), duration: 0.6, distance: 0, blur: 12) }
    ZStack(alignment: .topLeading) {
      RiseLine(text: "Give your Mac", style: head, x: 960, baseline: 590, anchor: .center, t: t, rise: 60.0, shadow: true)
        .look(out(4))
      RiseLine(text: "a second laptop.", style: head, x: 960, baseline: 700, anchor: .center, t: t, rise: 60.156, shadow: true)
        .look(out(3))
      installPill.look(out(2))
      Line(text: "notvm.ethandadev.com", style: TStyle(size: 36, weight: 650, tracking: -0.01, color: .white), x: 960, baseline: 962, anchor: .center)
        .shadow(color: .black.opacity(0.35), radius: 8, y: 1)
        .look(In.fadeUp(t, 62.5).then(out(1)))
      Line(text: "Free and open source. macOS 26 on Apple silicon.", style: TStyle(size: 22, weight: 450, color: .white.opacity(0.65)), x: 960, baseline: 1010, anchor: .center)
        .look(In.fadeUp(t, 63.125).then(out(0)))
    }
  }

  @ViewBuilder var installPill: some View {
    if t >= 61.25 {
      let text = "brew install --cask ethandadev/tap/notvm"
      let style = TStyle(size: 28, weight: 500, color: Palette.ink, mono: true)
      let tw = style.width(text)
      let w = tw + 2 * 40, h: CGFloat = 72
      let rise = Ease.spring(prog(t, 61.25, 0.7))
      let o = Ease.ease(prog(t, 61.25, 0.4))
      let reveal = CGFloat(prog(t, 61.25, 0.9375))
      let shape = Capsule()
      ZStack {
        shape.fill(Color.white)
        InsetShadow(shape: shape, color: .white.opacity(0.55), y: 1, blur: 1)
        InsetShadow(shape: shape, color: .black.opacity(0.14), y: -2, blur: 4)
        Text(text).styled(style).lineLimit(1).fixedSize()
          .mask(alignment: .leading) {
            let e = reveal * (tw + 60) - 30
            ZStack(alignment: .leading) {
              Rectangle().fill(Color.black).frame(width: max(0, e - 30))
              LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing)
                .frame(width: 60).offset(x: e - 30)
            }
            .frame(width: tw, height: 60, alignment: .leading)
          }
      }
      .frame(width: w, height: h)
      .background(OuterShadow(shape: shape, color: .black.opacity(0.35), y: 14, blur: 30, spread: -16))
      .offset(y: 50 * CGFloat(1 - rise))
      .blur(radius: 8 * CGFloat(1 - Ease.ease(prog(t, 61.25, 0.7))))
      .opacity(o)
      .centered(960, 808)
    }
  }
}
