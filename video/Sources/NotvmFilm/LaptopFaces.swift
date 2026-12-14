import SwiftUI

// The laptop's flat faces, drawn once in SwiftUI (after the site's .mac) and kept as textures.
// A generic aluminium laptop, the one on the app icon: thin bezel, keys, trackpad, a sleep light.

extension Color {
  static func hex(_ v: UInt32, _ a: Double = 1) -> Color {
    Color(red: Double((v >> 16) & 255) / 255, green: Double((v >> 8) & 255) / 255, blue: Double(v & 255) / 255).opacity(a)
  }
}

struct LidShape: Shape {
  var top: CGSize
  var bottom: CGSize
  func path(in r: CGRect) -> Path {
    var p = Path()
    let k: CGFloat = 0.5523
    p.move(to: CGPoint(x: r.minX + top.width, y: r.minY))
    p.addLine(to: CGPoint(x: r.maxX - top.width, y: r.minY))
    p.addCurve(to: CGPoint(x: r.maxX, y: r.minY + top.height),
               control1: CGPoint(x: r.maxX - top.width * (1 - k), y: r.minY), control2: CGPoint(x: r.maxX, y: r.minY + top.height * (1 - k)))
    p.addLine(to: CGPoint(x: r.maxX, y: r.maxY - bottom.height))
    p.addCurve(to: CGPoint(x: r.maxX - bottom.width, y: r.maxY),
               control1: CGPoint(x: r.maxX, y: r.maxY - bottom.height * (1 - k)), control2: CGPoint(x: r.maxX - bottom.width * (1 - k), y: r.maxY))
    p.addLine(to: CGPoint(x: r.minX + bottom.width, y: r.maxY))
    p.addCurve(to: CGPoint(x: r.minX, y: r.maxY - bottom.height),
               control1: CGPoint(x: r.minX + bottom.width * (1 - k), y: r.maxY), control2: CGPoint(x: r.minX, y: r.maxY - bottom.height * (1 - k)))
    p.addLine(to: CGPoint(x: r.minX, y: r.minY + top.height))
    p.addCurve(to: CGPoint(x: r.minX + top.width, y: r.minY),
               control1: CGPoint(x: r.minX, y: r.minY + top.height * (1 - k)), control2: CGPoint(x: r.minX + top.width * (1 - k), y: r.minY))
    p.closeSubpath()
    return p
  }
}

private let lidOutline = LidShape(top: CGSize(width: Mac.L * 0.023, height: Mac.H * 0.036), bottom: CGSize(width: Mac.L * 0.005, height: Mac.H * 0.008))

/// The open side of the lid: rim and black bezel around where the screen goes, and a camera.
struct LidFrontFace: View {
  var body: some View {
    ZStack(alignment: .topLeading) {
      lidOutline.fill(Color.hex(0x08080a))
      lidOutline.stroke(Color.hex(0x9a9ca4), lineWidth: 9).clipShape(lidOutline)
      lidOutline.stroke(Color.white.opacity(0.35), lineWidth: 2.5).clipShape(lidOutline)
      Circle().fill(Color.hex(0x1a2130)).frame(width: 10, height: 10).offset(x: Mac.L / 2 - 5, y: Mac.screenY / 2 - 3)
    }
    .frame(width: Mac.L, height: Mac.H)
  }
}

/// The back of the lid, with the ≠ set into the aluminium.
struct LidBackFace: View {
  var body: some View {
    ZStack {
      lidOutline.fill(LinearGradient(stops: [.init(color: .hex(0xeceef2), location: 0), .init(color: .hex(0xa9abb5), location: 0.55), .init(color: .hex(0xd7d8df), location: 1)],
                                     startPoint: UnitPoint(x: 0.2, y: 0.05), endPoint: UnitPoint(x: 0.8, y: 0.95)))
      lidOutline.stroke(Color.white.opacity(0.6), lineWidth: 6).clipShape(lidOutline)
      NotEqualShape().fill(LinearGradient(colors: [.hex(0x80828c), .hex(0x9c9ea8)], startPoint: .top, endPoint: .bottom))
        .frame(width: Mac.L * 0.075, height: Mac.L * 0.075 * 244 / 270)
        .shadow(color: .white.opacity(0.7), radius: 1, y: 3)
    }
    .frame(width: Mac.L, height: Mac.H)
  }
}

/// The icon's ≠: two bars and a leaning slash, all with round ends (measured from icon-1024).
struct NotEqualShape: Shape {
  func path(in r: CGRect) -> Path {
    let k = min(r.width / 270, r.height / 244)
    func q(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: r.midX + x * k, y: r.midY + y * k) }
    var p = Path()
    for (a, b) in [((-111.5, -40.0), (111.5, -40.0)), ((-111.5, 39.75), (111.5, 39.75)), ((52.0, -98.5), (-53.0, 98.5))] {
      var seg = Path()
      seg.move(to: q(a.0, a.1)); seg.addLine(to: q(b.0, b.1))
      p.addPath(Path(seg.cgPath.copy(strokingWithWidth: 47 * k, lineCap: .round, lineJoin: .round, miterLimit: 4)))
    }
    return p
  }
}

/// Keyboard, hinge and trackpad.
struct DeckFace: View {
  static let rows: [[CGFloat]] = [[1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1.6], [1.6, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
    [2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2.1], [2.6, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2.6],
    [1, 1, 1, 1.3, 5.6, 1.3, 1, 1, 1, 1]]

  var body: some View {
    let w = Mac.L, h = Mac.D
    let shape = UnevenRoundedRectangle(topLeadingRadius: w * 0.006, bottomLeadingRadius: w * 0.016, bottomTrailingRadius: w * 0.016, topTrailingRadius: w * 0.006)
    let kx = w * 0.07, ky = h * 0.06, kw = w * 0.86, kh = h * 0.52
    let pad = w * 0.01
    ZStack(alignment: .topLeading) {
      shape.fill(LinearGradient(stops: [.init(color: .hex(0xbfc1ca), location: 0), .init(color: .hex(0xe6e7ec), location: 0.3), .init(color: .hex(0xd3d5dc), location: 1)], startPoint: .top, endPoint: .bottom))
      UnevenRoundedRectangle(topLeadingRadius: 0, bottomLeadingRadius: w * 0.01, bottomTrailingRadius: w * 0.01, topTrailingRadius: 0)
        .fill(LinearGradient(colors: [.hex(0x2a2a2e), .hex(0x55565d)], startPoint: .top, endPoint: .bottom))
        .frame(width: w * 0.74, height: h * 0.022).offset(x: w * 0.13)
      ZStack(alignment: .topLeading) {
        RoundedRectangle(cornerRadius: w * 0.01).fill(Color.hex(0x1a1a1d))
        let rowGap = kh * 0.024
        let rowH = (kh - 2 * pad - rowGap * 5) / 6
        ForEach(0..<6, id: \.self) { r in
          let widths = DeckFace.rows[r]
          let gap = (kw - 2 * pad) * 0.007
          let unit = (kw - 2 * pad - gap * CGFloat(widths.count - 1)) / widths.reduce(0, +)
          ForEach(0..<widths.count, id: \.self) { i in
            let x0 = pad + widths[0..<i].reduce(0, +) * unit + CGFloat(i) * gap
            KeyCap()
              .frame(width: widths[i] * unit, height: rowH)
              .offset(x: x0, y: pad + CGFloat(r) * (rowH + rowGap))
          }
        }
      }
      .frame(width: kw, height: kh, alignment: .topLeading)
      .offset(x: kx, y: ky)
      RoundedRectangle(cornerRadius: w * 0.012)
        .fill(LinearGradient(colors: [.hex(0xd9dbe1), .hex(0xd0d2d9)], startPoint: .top, endPoint: .bottom))
        .overlay(RoundedRectangle(cornerRadius: w * 0.012).strokeBorder(Color.black.opacity(0.16), lineWidth: 3))
        .frame(width: w * 0.4, height: h * 0.33).offset(x: w * 0.3, y: h * 0.62)
    }
    .frame(width: w, height: h, alignment: .topLeading)
  }
}

struct KeyCap: View {
  var body: some View {
    GeometryReader { g in
      let r = min(g.size.width * 0.12, g.size.height * 0.18)
      RoundedRectangle(cornerRadius: r)
        .fill(LinearGradient(colors: [.hex(0x3a3a41), .hex(0x222226)], startPoint: .top, endPoint: .bottom))
        .overlay(RoundedRectangle(cornerRadius: r).strokeBorder(Color.white.opacity(0.08), lineWidth: 2))
    }
  }
}

/// The front edge of the base, with the scoop for opening the lid.
struct EdgeFace: View {
  var body: some View {
    let w = 0.99 * Mac.L, h = Mac.T
    ZStack(alignment: .topLeading) {
      UnevenRoundedRectangle(topLeadingRadius: 0, bottomLeadingRadius: w * 0.014, bottomTrailingRadius: w * 0.014, topTrailingRadius: 0)
        .fill(LinearGradient(stops: [.init(color: .hex(0xf4f5f8), location: 0), .init(color: .hex(0xc4c6ce), location: 0.45), .init(color: .hex(0x92949e), location: 1)], startPoint: .top, endPoint: .bottom))
      UnevenRoundedRectangle(topLeadingRadius: 0, bottomLeadingRadius: w * 0.056, bottomTrailingRadius: w * 0.056, topTrailingRadius: 0)
        .fill(Color.hex(0xa9abb5))
        .frame(width: w * 0.14, height: h * 0.45)
        .offset(x: w * 0.43)
    }
    .frame(width: w, height: h, alignment: .topLeading)
  }
}
