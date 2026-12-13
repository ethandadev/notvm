import SwiftUI

// The site's 3D laptop (style.css .mac), rebuilt from flat faces: a lid with a screen and a
// back, hinged to a deck with keys, a trackpad, two sides and a front edge with the sleep light.
// Each face is a SwiftUI view in its own coordinates, mapped onto the frame by a homography.

struct Pose: Sendable {
  var lid: Double
  var pitch: Double
  var yaw: Double
  var zoom: Double
  var cx: Double
  var cy: Double
  var persp: Double = 2200
  var lift: Double = 0     // px, upward

  static func blend(_ a: Pose, _ b: Pose, _ f: Double) -> Pose {
    Pose(lid: mix(a.lid, b.lid, f), pitch: mix(a.pitch, b.pitch, f), yaw: mix(a.yaw, b.yaw, f), zoom: mix(a.zoom, b.zoom, f),
         cx: mix(a.cx, b.cx, f), cy: mix(a.cy, b.cy, f), persp: mix(a.persp, b.persp, f), lift: mix(a.lift, b.lift, f))
  }
}

/// Laptop geometry in face-local units: the lid is L wide so that the screen is 1940 wide.
enum Mac {
  static let L: Double = 1940 / 0.972
  static let H: Double = 0.645 * L
  static let D: Double = 0.64 * L
  static let T: Double = 0.017 * L
  static let screenW: Double = 1940
  static let screenH: Double = 0.955 * H
  static let screenX: Double = 0.014 * L
  static let screenY: Double = 0.019 * H
}

/// Where everything is for one pose.
struct Rig {
  let pose: Pose
  let s: Double
  let cam: Camera

  init(_ p: Pose) {
    pose = p
    s = p.zoom * 900 / Mac.L
    let cy = p.cy - p.lift
    cam = Camera(d: p.persp, ox: p.cx, oy: cy - 0.32 * Mac.H * s)
  }

  /// Model space (hinge at the origin) to camera space.
  @inline(__always) func world(_ m: V3) -> V3 {
    let r = rotX(rotY(m, pose.yaw), pose.pitch)
    return V3(r.x * s + pose.cx, r.y * s + pose.cy - pose.lift, r.z * s)
  }
  @inline(__always) func lidPoint(_ p: V3) -> V3 { let r = rotX(p, pose.lid); return V3(r.x, r.y - Mac.T / 2, r.z) }

  /// A face from a model-space origin and axes.
  func face(_ o: V3, _ u: V3, _ v: V3) -> Face {
    let wo = world(o)
    return Face(o: wo, u: world(o + u) - wo, v: world(o + v) - wo)
  }
  func lidFace(_ o: V3, _ u: V3, _ v: V3) -> Face {
    let lo = lidPoint(o)
    return face(lo, lidPoint(o + u) - lo, lidPoint(o + v) - lo)
  }

  var lidFront: Face { lidFace(V3(-Mac.L / 2, -Mac.H, 0), V3(1, 0, 0), V3(0, 1, 0)) }
  var lidBack: Face { lidFace(V3(Mac.L / 2, -Mac.H, -Mac.T / 2), V3(-1, 0, 0), V3(0, 1, 0)) }
  var lidTop: Face { lidFace(V3(-0.48 * Mac.L, -Mac.H, 0), V3(1, 0, 0), V3(0, 0, -1)) }
  var lidLeft: Face { lidFace(V3(-Mac.L / 2, -Mac.H, -Mac.T / 2), V3(0, 0, 1), V3(0, 1, 0)) }
  var lidRight: Face { lidFace(V3(Mac.L / 2, -Mac.H, 0), V3(0, 0, -1), V3(0, 1, 0)) }
  var screen: Face { lidFace(V3(-Mac.L / 2 + Mac.screenX, -Mac.H + Mac.screenY, 0), V3(1, 0, 0), V3(0, 1, 0)) }
  var deckTop: Face { face(V3(-Mac.L / 2, 0, 0), V3(1, 0, 0), V3(0, 0, 1)) }
  var floor: Face { face(V3(-0.57 * Mac.L, 2.4 * Mac.T, 0), V3(1, 0, 0), V3(0, 0, 1)) }
  var edge: Face { face(V3(-0.495 * Mac.L, 0, Mac.D), V3(1, 0, 0), V3(0, 1, 0)) }
  var sideLeft: Face { face(V3(-Mac.L / 2, 0, 0), V3(0, 0, 1), V3(0, 1, 0)) }
  var sideRight: Face { face(V3(Mac.L / 2, 0, 0.976 * Mac.D), V3(0, 0, -1), V3(0, 1, 0)) }

  /// A point on the screen (screen-local px) in frame coordinates.
  func screenPoint(_ x: Double, _ y: Double) -> CGPoint { cam.project(screen.point(x, y)) }

  var screenBounds: CGRect {
    let c = screen.corners(cam, w: Mac.screenW, h: Mac.screenH)
    let xs = c.map(\.x), ys = c.map(\.y)
    return CGRect(x: xs.min()!, y: ys.min()!, width: xs.max()! - xs.min()!, height: ys.max()! - ys.min()!)
  }

  /// Frame position of the sleep light, and how big a local px is there.
  var sleepLight: CGPoint { cam.project(edge.point(0.495 * Mac.L, Mac.T * 0.25)) }

  /// The top of the lid in frame coordinates (for checking framing).
  var lidTopY: Double {
    let c = lidFront.corners(cam, w: Mac.L, h: Mac.H)
    return min(c[0].y, c[1].y)
  }

  /// On-frame width of the screen (for choosing a texture size).
  var screenWidthOnFrame: Double {
    let a = screenPoint(0, Mac.screenH / 2), b = screenPoint(Mac.screenW, Mac.screenH / 2)
    return hypot(b.x - a.x, b.y - a.y)
  }
}

/// How the laptop is lit and what its lights do.
struct MacLook {
  var opacity: Double = 1
  var blur: CGFloat = 0
  var sleep: Double = 0          // sleep light, 0...1
  var tint: Double = 0           // cool finale rim light, 0...1
  var brightness: Double = 1     // screen
  var glare = CGPoint(x: 0.3, y: 0.0)   // in screen units 0...1
  var glareAlpha: Double = 0.16
  var shadowAlpha: Double = 1
  var screenRadius: CGFloat = Mac.screenW * 0.01
}

struct Laptop<ScreenContent: View>: View {
  let rig: Rig
  let look: MacLook
  @ViewBuilder var screen: ScreenContent

  var body: some View {
    let cam = rig.cam
    let lidFront = rig.lidFront, lidBack = rig.lidBack
    let frontFacing = lidFront.facing(cam, w: Mac.L, h: Mac.H)
    let sideL = rig.sideLeft, sideR = rig.sideRight
    let edge = rig.edge
    let lidL = rig.lidLeft, lidR = rig.lidRight
    let tintColor = Palette.rgb(120, 110, 255)
    let tint = 0.25 * look.tint

    Layer {
      // floor shadow
      FloorShadow(alpha: look.shadowAlpha * (1 - 0.35 * look.tint))
        .frame(width: 1.14 * Mac.L, height: 1.16 * Mac.D)
        .projectionEffect(rig.floor.projection(cam))
      if sideL.facing(cam, w: 0.976 * Mac.D, h: Mac.T) {
        Metal(colors: [Palette.hex(0xcfd1d9), Palette.hex(0x94969f)], tint: tint, tintColor: tintColor)
          .frame(width: 0.976 * Mac.D, height: Mac.T).projectionEffect(sideL.projection(cam))
      }
      if sideR.facing(cam, w: 0.976 * Mac.D, h: Mac.T) {
        Metal(colors: [Palette.hex(0xcfd1d9), Palette.hex(0x94969f)], tint: tint, tintColor: tintColor)
          .frame(width: 0.976 * Mac.D, height: Mac.T).projectionEffect(sideR.projection(cam))
      }
      if edge.facing(cam, w: 0.99 * Mac.L, h: Mac.T) {
        Edge(sleep: look.sleep, tint: tint, tintColor: tintColor)
          .frame(width: 0.99 * Mac.L, height: Mac.T).projectionEffect(edge.projection(cam))
      }
      DeckTop(tint: tint, tintColor: tintColor)
        .frame(width: Mac.L, height: Mac.D).projectionEffect(rig.deckTop.projection(cam))
      if lidL.facing(cam, w: Mac.T / 2, h: Mac.H) {
        Metal(colors: [Palette.hex(0xd6d8df), Palette.hex(0xa9abb5)], tint: tint, tintColor: tintColor, horizontal: true)
          .frame(width: Mac.T / 2, height: Mac.H).projectionEffect(lidL.projection(cam))
      }
      if lidR.facing(cam, w: Mac.T / 2, h: Mac.H) {
        Metal(colors: [Palette.hex(0xd6d8df), Palette.hex(0xa9abb5)], tint: tint, tintColor: tintColor, horizontal: true)
          .frame(width: Mac.T / 2, height: Mac.H).projectionEffect(lidR.projection(cam))
      }
      if frontFacing {
        LidFront(look: look) { screen }
          .frame(width: Mac.L, height: Mac.H).projectionEffect(lidFront.projection(cam))
      } else {
        LidBack(tint: tint, tintColor: tintColor)
          .frame(width: Mac.L, height: Mac.H).projectionEffect(lidBack.projection(cam))
      }
      Metal(colors: [Palette.hex(0xc4c6ce), Palette.hex(0xb0b2bb)], tint: tint, tintColor: tintColor)
        .frame(width: 0.96 * Mac.L, height: Mac.T / 2).projectionEffect(rig.lidTop.projection(cam))
      if look.sleep > 0.002 {
        SleepGlow(level: look.sleep).centered(rig.sleepLight.x, rig.sleepLight.y)
      }
    }
    .compositingGroup()
    .blur(radius: look.blur)
    .opacity(look.opacity)
  }
}

struct FloorShadow: View {
  var alpha: Double
  var body: some View {
    EllipticalGradient(stops: [
      .init(color: .black.opacity(0.3 * alpha), location: 0),
      .init(color: .black.opacity(0.16 * alpha), location: 0.62),
      .init(color: .black.opacity(0), location: 1),
    ], center: .center, startRadiusFraction: 0, endRadiusFraction: 0.5)
  }
}

struct Metal: View {
  var colors: [Color]
  var tint: Double
  var tintColor: Color
  var horizontal = false
  var body: some View {
    ZStack {
      LinearGradient(colors: colors, startPoint: horizontal ? .leading : .top, endPoint: horizontal ? .trailing : .bottom)
      tintColor.opacity(tint)
    }
  }
}

struct Edge: View {
  var sleep: Double
  var tint: Double
  var tintColor: Color
  var body: some View {
    GeometryReader { g in
      let w = g.size.width, h = g.size.height
      ZStack(alignment: .topLeading) {
        UnevenRoundedRectangle(topLeadingRadius: 0, bottomLeadingRadius: w * 0.014, bottomTrailingRadius: w * 0.014, topTrailingRadius: 0)
          .fill(LinearGradient(stops: [.init(color: Palette.hex(0xf4f5f8), location: 0), .init(color: Palette.hex(0xc4c6ce), location: 0.45), .init(color: Palette.hex(0x92949e), location: 1)], startPoint: .top, endPoint: .bottom))
        tintColor.opacity(tint)
        // the scoop under the lid, which is also the sleep light
        UnevenRoundedRectangle(topLeadingRadius: 0, bottomLeadingRadius: w * 0.14 * 0.4, bottomTrailingRadius: w * 0.14 * 0.4, topTrailingRadius: 0)
          .fill(Palette.hex(0xa9abb5))
          .overlay(UnevenRoundedRectangle(topLeadingRadius: 0, bottomLeadingRadius: w * 0.14 * 0.4, bottomTrailingRadius: w * 0.14 * 0.4, topTrailingRadius: 0).fill(Color.white.opacity(sleep)))
          .frame(width: w * 0.14, height: h * 0.45)
          .offset(x: w * 0.43)
      }
    }
  }
}

/// The halo of the sleep light, drawn facing the viewer.
struct SleepGlow: View {
  var level: Double
  var body: some View {
    ZStack {
      Ellipse().fill(Palette.rgb(80, 170, 255, 0.7 * level)).frame(width: 150, height: 46).blur(radius: 15)
      Ellipse().fill(Color.white.opacity(0.95 * level)).frame(width: 100, height: 18).blur(radius: 7)
      Capsule().fill(Color.white.opacity(level)).frame(width: 62, height: 5)
    }
    .frame(width: 220, height: 120)
  }
}

struct DeckTop: View {
  var tint: Double
  var tintColor: Color
  static let rows: [[CGFloat]] = [[1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1.6], [1.6, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
    [2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2.1], [2.6, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2.6],
    [1, 1, 1, 1.3, 5.6, 1.3, 1, 1, 1, 1]]

  var body: some View {
    GeometryReader { g in
      let w = g.size.width, h = g.size.height
      let shape = UnevenRoundedRectangle(topLeadingRadius: w * 0.006, bottomLeadingRadius: w * 0.016, bottomTrailingRadius: w * 0.016, topTrailingRadius: w * 0.006)
      ZStack(alignment: .topLeading) {
        shape.fill(LinearGradient(stops: [.init(color: Palette.hex(0xbfc1ca), location: 0), .init(color: Palette.hex(0xe6e7ec), location: 0.3), .init(color: Palette.hex(0xd3d5dc), location: 1)], startPoint: .top, endPoint: .bottom))
        // hinge
        UnevenRoundedRectangle(topLeadingRadius: 0, bottomLeadingRadius: w * 0.01, bottomTrailingRadius: w * 0.01, topTrailingRadius: 0)
          .fill(LinearGradient(colors: [Palette.hex(0x2a2a2e), Palette.hex(0x55565d)], startPoint: .top, endPoint: .bottom))
          .frame(width: w * 0.74, height: h * 0.022).offset(x: w * 0.13)
        // keyboard well
        let kx = w * 0.07, ky = h * 0.06, kw = w * 0.86, kh = h * 0.52
        let pad = w * 0.01
        ZStack(alignment: .topLeading) {
          RoundedRectangle(cornerRadius: w * 0.02 * 0.5).fill(Palette.hex(0x1a1a1d))
          let rowGap = kh * 0.024
          let rowH = (kh - 2 * pad - rowGap * 5) / 6
          ForEach(0..<6, id: \.self) { r in
            let widths = DeckTop.rows[r]
            let gap = (kw - 2 * pad) * 0.007
            let unit = (kw - 2 * pad - gap * CGFloat(widths.count - 1)) / widths.reduce(0, +)
            ForEach(0..<widths.count, id: \.self) { i in
              let x0 = pad + widths[0..<i].reduce(0, +) * unit + CGFloat(i) * gap
              Key(touchID: r == 0 && i == widths.count - 1)
                .frame(width: widths[i] * unit, height: rowH)
                .offset(x: x0, y: pad + CGFloat(r) * (rowH + rowGap))
            }
          }
        }
        .frame(width: kw, height: kh)
        .offset(x: kx, y: ky)
        // trackpad
        RoundedRectangle(cornerRadius: w * 0.012)
          .fill(LinearGradient(colors: [Palette.hex(0xd9dbe1), Palette.hex(0xd0d2d9)], startPoint: .top, endPoint: .bottom))
          .overlay(RoundedRectangle(cornerRadius: w * 0.012).strokeBorder(Color.black.opacity(0.16), lineWidth: 3))
          .insetShadow(RoundedRectangle(cornerRadius: w * 0.012), .white.opacity(0.6), y: 3, blur: 14)
          .frame(width: w * 0.4, height: h * 0.33).offset(x: w * 0.3, y: h * 0.62)
        tintColor.opacity(tint).clipShape(shape)
      }
    }
  }
}

struct Key: View {
  var touchID: Bool
  var body: some View {
    GeometryReader { g in
      let r = min(g.size.width * 0.12, g.size.height * 0.18)
      ZStack {
        RoundedRectangle(cornerRadius: r).fill(LinearGradient(colors: [Palette.hex(0x35353b), Palette.hex(0x232327)], startPoint: .top, endPoint: .bottom))
        RoundedRectangle(cornerRadius: r).fill(Color.clear)
          .insetShadow(RoundedRectangle(cornerRadius: r), .white.opacity(0.12), y: 2, blur: 0)
        if touchID {
          Circle().strokeBorder(Palette.hex(0x6a6b73), lineWidth: g.size.height * 0.08)
            .frame(width: g.size.height * 0.62, height: g.size.height * 0.62)
        }
      }
    }
  }
}

struct LidBack: View {
  var tint: Double
  var tintColor: Color
  var body: some View {
    let shape = LidShape(top: CGSize(width: Mac.L * 0.023, height: Mac.H * 0.036), bottom: CGSize(width: Mac.L * 0.005, height: Mac.H * 0.008))
    ZStack {
      shape.fill(LinearGradient(stops: [.init(color: Palette.hex(0xeceef2), location: 0), .init(color: Palette.hex(0xa9abb5), location: 0.55), .init(color: Palette.hex(0xd7d8df), location: 1)],
                                startPoint: UnitPoint(x: 0.2, y: 0.05), endPoint: UnitPoint(x: 0.8, y: 0.95)))
      AppIcon(size: Mac.L * 0.11).opacity(0.9)
      tintColor.opacity(tint).clipShape(shape)
    }
  }
}

struct LidFront<Content: View>: View {
  let look: MacLook
  @ViewBuilder var content: Content
  var body: some View {
    let shape = LidShape(top: CGSize(width: Mac.L * 0.023, height: Mac.H * 0.036), bottom: CGSize(width: Mac.L * 0.005, height: Mac.H * 0.008))
    ZStack(alignment: .topLeading) {
      shape.fill(Palette.hex(0x0b0b0e))
      shape.stroke(Palette.hex(0x8e9098), lineWidth: 7).clipShape(shape)
      ZStack(alignment: .topLeading) {
        Color.black
        content
        // the backlight follows the lid
        Color.black.opacity(1 - look.brightness)
        RadialGradient(stops: [.init(color: .white.opacity(look.glareAlpha), location: 0), .init(color: .white.opacity(0), location: 0.55)],
                       center: UnitPoint(x: look.glare.x, y: look.glare.y), startRadius: 0, endRadius: 1400)
        Notch().frame(width: Mac.screenW * 0.124, height: Mac.screenH * 0.035).offset(x: Mac.screenW * 0.438)
      }
      .frame(width: Mac.screenW, height: Mac.screenH)
      .clipShape(RoundedRectangle(cornerRadius: look.screenRadius))
      .offset(x: Mac.screenX, y: Mac.screenY)
    }
  }
}

struct Notch: View {
  var body: some View {
    GeometryReader { g in
      let w = g.size.width, h = g.size.height
      ZStack {
        UnevenRoundedRectangle(topLeadingRadius: 0, bottomLeadingRadius: min(w * 0.07, h * 0.34), bottomTrailingRadius: min(w * 0.07, h * 0.34), topTrailingRadius: 0)
          .fill(Palette.hex(0x0b0b0e))
        Circle().fill(Palette.hex(0x05070b)).frame(width: h * 0.44, height: h * 0.44)
        Circle().fill(Palette.hex(0x223552)).frame(width: h * 0.26, height: h * 0.26)
        Circle().fill(Color.white.opacity(0.25)).frame(width: h * 0.07, height: h * 0.07).offset(x: -h * 0.05, y: -h * 0.05)
      }
    }
  }
}
