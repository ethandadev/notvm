import SwiftUI

// What the laptop's screen shows, in the screen's own coordinates (1940x1229): the firmware
// logo while it boots, Linux pouring in, Windows pouring over it, Linux pouring back, and the
// little demonstrations the feature tiles set off.

/// The site's pour: a circle from (50%, 100%) growing to `to` (CSS percent of the box's
/// normalised diagonal) while the picture settles from 1.08 to 1.
struct Pour<Content: View>: View {
  let p: Double            // eased progress 0...1
  var to: Double = 1.6
  @ViewBuilder var content: Content
  var body: some View {
    let w = DesktopSize.w, h = DesktopSize.h
    let ref = sqrt((w * w + h * h) / 2)
    let r = ref * CGFloat(to * p)
    content
      .scaleEffect(1.08 - 0.08 * CGFloat(p), anchor: UnitPoint(x: 0.5, y: 1))
      .clipShape(CircleClip(cx: w / 2, cy: h, r: r))
  }
}

struct ScreenView: View {
  let t: Double
  let px: CGFloat          // screen units per frame pixel

  var body: some View {
    let w = DesktopSize.w, h = DesktopSize.h
    ZStack(alignment: .topLeading) {
      Color.black
      // backlight and firmware logo while it boots
      if t < 8.5 {
        Palette.hex(0x0b0b10).opacity(ease(t, 3.0, 0.4))
        boot
      }
      if t >= 7.5 && t < 23.5 { linuxLayer(pourAt: 7.5, to: 1.6) }
      if t >= 22.5 && t < 43.5 {
        Pour(p: ease(t, 22.5, 0.9), to: 1.25) { Tex(image: Assets.windows) }
      }
      if t >= 42.5 { linuxLayer(pourAt: 42.5, to: 1.6) }
      demos
    }
    .frame(width: w, height: h, alignment: .topLeading)
  }

  var boot: some View {
    let logo = In.fadeUp(t, 3.75, distance: 18 * px, blur: 8 * px).then(Out.fade(t, 7.2, duration: 0.3, distance: 0, blur: 4 * px))
    let line = In.fadeUp(t, 4.6, duration: 0.5, distance: 0, blur: 0).then(Out.fade(t, 7.2, duration: 0.3, distance: 0, blur: 0))
    let lw = DesktopSize.w * 0.18, lh = max(2 * px, 4)
    let fill = ease(t, 5.0, 2.0)
    return ZStack(alignment: .topLeading) {
      FirmwareLogo(size: 64 * px).opacity(0.85).look(logo)
        .centered(DesktopSize.w / 2, DesktopSize.h / 2 - 40 * px)
      ZStack(alignment: .leading) {
        Capsule().fill(Color.white.opacity(0.15))
        Capsule().fill(Color.white.opacity(0.85)).frame(width: lw * CGFloat(fill))
      }
      .frame(width: lw, height: lh)
      .opacity(line.opacity)
      .centered(DesktopSize.w / 2, DesktopSize.h / 2 + 46 * px)
    }
  }

  /// Linux, with its cursor and whatever the tiles do to it.
  @ViewBuilder func linuxLayer(pourAt: Double, to: Double) -> some View {
    let p = ease(t, pourAt, 0.9)
    Pour(p: p, to: to) { linux }
  }

  var linux: some View {
    ZStack(alignment: .topLeading) {
      // the update: the wallpaper warms, then the snapshot pours the original back
      if t >= 45.3125 && t < 46.4 {
        if t < 45.625 {
          Tex(image: Assets.linux)
          Tex(image: Assets.linuxWarm).opacity(ease(t, 45.3125, 0.3125))
        } else {
          Tex(image: Assets.linuxWarm)
          Pour(p: ease(t, 45.625, 0.6), to: 1.6) { Tex(image: Assets.linux) }
        }
      } else {
        Tex(image: Assets.linux)
      }
      cursor
      downloadsIcon
    }
    .frame(width: DesktopSize.w, height: DesktopSize.h, alignment: .topLeading)
  }

  /// Konsole's block cursor, pulsing on a smooth 1 s sine.
  var cursor: some View {
    let c = LinuxLayout.cursorEnd
    let a = 0.5 + 0.5 * cos(2 * .pi * t)
    return RoundedRectangle(cornerRadius: 1.5).fill(Palette.hex(0xfcfcfc).opacity(0.9 * a))
      .frame(width: Typo_charWidth, height: 30)
      .at(c.x, c.y - 24)
  }

  /// aurora.png arriving in Dolphin's Downloads.
  @ViewBuilder var downloadsIcon: some View {
    if t >= 48.59 {
      let s = springValue(t, start: 48.59, from: 0, to: 1, stiffness: 260, damping: 17)
      let slot = LinuxLayout.slot
      VStack(spacing: 10) {
        AuroraThumb(cornerFold: true).frame(width: 66, height: 82).frame(width: 96, height: 82)
        Text("aurora.png").styled(TStyle(size: 18, weight: 450, color: Palette.hex(0x232629))).lineLimit(1).fixedSize()
          .padding(.horizontal, 6).padding(.vertical, 1)
          .background(RoundedRectangle(cornerRadius: 4).fill(Palette.hex(0x3daee9).opacity(0.25 * (1 - ease(t, 49.6, 1.0)))))
      }
      .frame(width: 110, height: 150, alignment: .top)
      .scaleEffect(CGFloat(max(0, s)))
      .opacity(clamp01(s * 3))
      .at(slot.minX, slot.minY)
    }
  }

  @ViewBuilder var demos: some View {
    let w = DesktopSize.w, h = DesktopSize.h
    // the update line along the bottom of the screen
    if t >= 45.3125 && t < 46.2 {
      let f = ease(t, 45.3125, 0.3125)
      let o = 1 - ease(t, 45.625, 0.35, Ease.exit)
      Capsule().fill(Color.white.opacity(0.9 * o)).frame(width: w * CGFloat(f), height: 2 * px)
        .at(0, h - 2 * px - 6)
    }
    // the snapshot's history glyph spinning at the centre
    if t >= 45.625 && t < 46.3 {
      let u = prog(t, 45.625, 0.6)
      let o = sin(.pi * u)
      HistoryGlyph(progress: 1, color: Palette.hex(0xff9500), lineWidth: 1.7 / 24 * 64 * px)
        .frame(width: 64 * px, height: 64 * px)
        .rotationEffect(.degrees(-300 * Ease.ease(u)))
        .opacity(o)
        .scaleEffect(0.85 + 0.15 * CGFloat(o))
        .centered(w / 2, h / 2)
    }
    // corner brackets springing out to the corners
    if t >= 46.5625 && t < 47.5 {
      let s = springValue(t, start: 46.5625, from: 0, to: 1, stiffness: 170, damping: 16)
      let o = Ease.ease(prog(t, 46.5625, 0.12)) * (1 - ease(t, 47.0625, 0.3))
      let inset = (1 - CGFloat(s)) * 0.3      // 60% inset box grows to the corners
      let m = 26 * px
      let bx = w * inset + m, by = h * inset + m
      Brackets(len: 70 * px, lineWidth: 3 * px)
        .frame(width: w - 2 * bx, height: h - 2 * by)
        .foregroundStyle(Palette.blue)
        .opacity(o)
        .at(bx, by)
    }
    // the ring around the screen while a file is dragged onto it
    if t >= 48.125 && t < 49.3 {
      let o = ease(t, 48.125, 0.3) * (1 - ease(t, 48.6, 0.5))
      RoundedRectangle(cornerRadius: 22).strokeBorder(Palette.blue.opacity(0.6 * o), lineWidth: 3 * px)
        .frame(width: w, height: h)
    }
  }
}

/// Four corner brackets (the Dive in glyph), drawn at the corners of their frame.
struct Brackets: View {
  let len: CGFloat
  let lineWidth: CGFloat
  var body: some View {
    Canvas { ctx, size in
      let w = size.width, h = size.height
      var p = Path()
      p.move(to: CGPoint(x: 0, y: len)); p.addLine(to: .zero); p.addLine(to: CGPoint(x: len, y: 0))
      p.move(to: CGPoint(x: w - len, y: 0)); p.addLine(to: CGPoint(x: w, y: 0)); p.addLine(to: CGPoint(x: w, y: len))
      p.move(to: CGPoint(x: w, y: h - len)); p.addLine(to: CGPoint(x: w, y: h)); p.addLine(to: CGPoint(x: w - len, y: h))
      p.move(to: CGPoint(x: len, y: h)); p.addLine(to: CGPoint(x: 0, y: h)); p.addLine(to: CGPoint(x: 0, y: h - len))
      ctx.stroke(p, with: .foreground, style: StrokeStyle(lineWidth: lineWidth, lineCap: .round, lineJoin: .round))
    }
  }
}

/// A rounded document with an aurora thumbnail: aurora.png.
struct AuroraThumb: View {
  var cornerFold = false
  var body: some View {
    GeometryReader { g in
      let w = g.size.width, h = g.size.height
      let shape = RoundedRectangle(cornerRadius: w * 0.12, style: .continuous)
      ZStack {
        shape.fill(Color.white)
        ZStack {
          Palette.hex(0xf5f5f7)
          RadialGradient(colors: [Palette.rgb(154, 91, 255, 0.9), Palette.rgb(154, 91, 255, 0)], center: UnitPoint(x: 0.3, y: 0.3), startRadius: 0, endRadius: w * 0.7)
          RadialGradient(colors: [Palette.rgb(255, 122, 89, 0.85), Palette.rgb(255, 122, 89, 0)], center: UnitPoint(x: 0.8, y: 0.55), startRadius: 0, endRadius: w * 0.65)
          RadialGradient(colors: [Palette.rgb(47, 155, 255, 0.8), Palette.rgb(47, 155, 255, 0)], center: UnitPoint(x: 0.35, y: 0.85), startRadius: 0, endRadius: w * 0.6)
          RadialGradient(colors: [Palette.rgb(255, 95, 162, 0.7), Palette.rgb(255, 95, 162, 0)], center: UnitPoint(x: 0.75, y: 0.15), startRadius: 0, endRadius: w * 0.5)
        }
        .clipShape(RoundedRectangle(cornerRadius: w * 0.07, style: .continuous))
        .padding(w * 0.07)
        shape.strokeBorder(Color.black.opacity(0.12), lineWidth: max(1, w * 0.015))
      }
      .frame(width: w, height: h)
      .background(OuterShadow(shape: shape, color: .black.opacity(0.28), y: h * 0.05, blur: h * 0.14))
    }
  }
}
