import SwiftUI

// The notvm app icon, drawn: a dark rounded square holding a silver laptop whose screen glows
// purple into coral with a white "not equal" sign. Also the white outline used as the firmware logo.

struct AppIcon: View {
  var size: CGFloat
  var body: some View {
    let s = size / 100
    ZStack {
      RoundedRectangle(cornerRadius: 22 * s, style: .continuous)
        .fill(LinearGradient(colors: [Palette.hex(0x2a2b35), Palette.hex(0x14141b)], startPoint: .top, endPoint: .bottom))
      RoundedRectangle(cornerRadius: 22 * s, style: .continuous)
        .strokeBorder(LinearGradient(colors: [.white.opacity(0.28), .white.opacity(0.04), .white.opacity(0.1)], startPoint: .top, endPoint: .bottom), lineWidth: max(0.6, 1.2 * s))
      // lid
      RoundedRectangle(cornerRadius: 4 * s, style: .continuous)
        .fill(LinearGradient(colors: [Palette.hex(0xf1f2f6), Palette.hex(0xc5c7cf)], startPoint: .top, endPoint: .bottom))
        .frame(width: 60 * s, height: 41 * s)
        .offset(y: -5 * s)
      ZStack {
        LinearGradient(colors: [Palette.hex(0x5b3ce0), Palette.hex(0x8a4ff0), Palette.hex(0xd65fa5)], startPoint: .top, endPoint: .bottom)
        // coral hills along the bottom of the screen
        Path { p in
          p.move(to: CGPoint(x: 0, y: 23 * s))
          p.addCurve(to: CGPoint(x: 54 * s, y: 21 * s), control1: CGPoint(x: 18 * s, y: 15 * s), control2: CGPoint(x: 34 * s, y: 28 * s))
          p.addLine(to: CGPoint(x: 54 * s, y: 35 * s)); p.addLine(to: CGPoint(x: 0, y: 35 * s)); p.closeSubpath()
        }.fill(LinearGradient(colors: [Palette.hex(0xf27a6a), Palette.hex(0xe9685c)], startPoint: .top, endPoint: .bottom))
        // ≠
        ZStack {
          Capsule().fill(.white).frame(width: 18 * s, height: 3.2 * s).offset(y: -3.4 * s)
          Capsule().fill(.white).frame(width: 18 * s, height: 3.2 * s).offset(y: 3.4 * s)
          Capsule().fill(.white).frame(width: 3.2 * s, height: 19 * s).rotationEffect(.degrees(28))
        }.offset(y: -1 * s)
      }
      .frame(width: 54 * s, height: 35 * s)
      .clipShape(RoundedRectangle(cornerRadius: 1.6 * s, style: .continuous))
      .offset(y: -5 * s)
      // base
      ZStack {
        UnevenRoundedRectangle(topLeadingRadius: 1 * s, bottomLeadingRadius: 4 * s, bottomTrailingRadius: 4 * s, topTrailingRadius: 1 * s, style: .continuous)
          .fill(LinearGradient(colors: [Palette.hex(0xe9eaef), Palette.hex(0xa4a7b1)], startPoint: .top, endPoint: .bottom))
          .frame(width: 74 * s, height: 6 * s)
        UnevenRoundedRectangle(topLeadingRadius: 0, bottomLeadingRadius: 2 * s, bottomTrailingRadius: 2 * s, topTrailingRadius: 0)
          .fill(Palette.hex(0x9a9ca6)).frame(width: 12 * s, height: 1.8 * s).offset(y: -2.1 * s)
      }.offset(y: 18.5 * s)
    }
    .frame(width: size, height: size)
  }
}

/// The firmware logo: the icon's laptop in white outline.
struct FirmwareLogo: View {
  var size: CGFloat
  var body: some View {
    let s = size / 100
    let lw = max(1, 3.2 * s)
    ZStack {
      RoundedRectangle(cornerRadius: 22 * s, style: .continuous).strokeBorder(.white, lineWidth: lw)
      RoundedRectangle(cornerRadius: 4 * s, style: .continuous).strokeBorder(.white, lineWidth: lw)
        .frame(width: 56 * s, height: 38 * s).offset(y: -5 * s)
      ZStack {
        Capsule().fill(.white).frame(width: 16 * s, height: lw).offset(y: -3.2 * s)
        Capsule().fill(.white).frame(width: 16 * s, height: lw).offset(y: 3.2 * s)
        Capsule().fill(.white).frame(width: lw, height: 17 * s).rotationEffect(.degrees(28))
      }.offset(y: -5 * s)
      RoundedRectangle(cornerRadius: 3 * s, style: .continuous).strokeBorder(.white, lineWidth: lw)
        .frame(width: 70 * s, height: 7 * s).offset(y: 18 * s)
    }
    .frame(width: size, height: size)
  }
}
