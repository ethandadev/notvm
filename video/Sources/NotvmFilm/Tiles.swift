import SwiftUI

// "Made to live in": the six feature tiles with the site's own icons, drawn on as they land,
// and the props for their demonstrations (the dropped file and the Get an Installer sheet).

enum Icons {
  static let moon = ["M20 14.5A8.5 8.5 0 0 1 9.5 4 8.5 8.5 0 1 0 20 14.5Z"]
  static let history = ["M4 12a8 8 0 1 0 2.4-5.7L4 8.6M4 4v4.6h4.6", "M12 8v4.5l3 2"]
  static let brackets = ["M9 4H4v5M15 4h5v5M20 15v5h-5M4 15v5h5"]
  static let folder = ["M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"]
  static let download = ["M12 3v12m-5-5 5 5 5-5", "M5 20h14"]
  static let gaugeArc = ["M4 17a8 8 0 1 1 16 0"]
}

/// One of the site's 24-unit stroke icons, drawn on from 0 to `progress`.
struct StrokeIcon: View {
  let paths: [String]
  var progress: Double = 1
  let color: Color
  var lineWidth: CGFloat? = nil
  var needle: Double? = nil         // for the gauge: needle position along its arc, 0...1

  var body: some View {
    Canvas { ctx, size in
      let k = size.width / 24
      let lw = lineWidth ?? 1.7 * k
      let style = StrokeStyle(lineWidth: lw, lineCap: .round, lineJoin: .round)
      let tr = CGAffineTransform(scaleX: k, y: k)
      for d in paths {
        let p = SVG.path(d).applying(tr)
        ctx.stroke(p.trimmedPath(from: 0, to: CGFloat(clamp01(progress))), with: .color(color), style: style)
      }
      if let n = needle {
        // from the hub (12, 17) toward the arc, 5/8 of the way out
        let a = Double.pi * (1 - n)
        let hub = CGPoint(x: 12 * k, y: 17 * k)
        let tip = CGPoint(x: hub.x + CGFloat(cos(a)) * 6.4 * k, y: hub.y - CGFloat(sin(a)) * 6.4 * k)
        var p = Path(); p.move(to: hub); p.addLine(to: tip)
        ctx.stroke(p.trimmedPath(from: 0, to: CGFloat(clamp01(progress))), with: .color(color), style: style)
      }
    }
  }
}

struct HistoryGlyph: View {
  var progress: Double = 1
  let color: Color
  var lineWidth: CGFloat? = nil
  var body: some View { StrokeIcon(paths: Icons.history, progress: progress, color: color, lineWidth: lineWidth) }
}

struct TileSpec {
  let title: String
  let body: String
  let icon: [String]
  let tint: Color
  let left: Bool
  let top: CGFloat
  let at: Double
}

enum TileData {
  static let all: [TileSpec] = [
    TileSpec(title: "Suspend it", body: "Close a running machine. Come back to every window where you left it.", icon: Icons.moon, tint: Palette.hex(0x5e5ce6), left: true, top: 290, at: 43.75),
    TileSpec(title: "Turn back time", body: "Snapshot a disk before an update, clone a whole machine, or keep one as a template.", icon: Icons.history, tint: Palette.hex(0xff9500), left: false, top: 290, at: 45.0),
    TileSpec(title: "Dive in", body: "Immersive mode gives it your whole screen and keyboard, \u{2318}Tab included.", icon: Icons.brackets, tint: Palette.hex(0x0071e3), left: true, top: 500, at: 46.25),
    TileSpec(title: "Share with it", body: "Hand it a folder, drop files on its window, and copy and paste text and pictures with a small optional script.", icon: Icons.folder, tint: Palette.hex(0x00a39b), left: false, top: 500, at: 47.5),
    TileSpec(title: "Get an installer", body: "Debian, Ubuntu Server and Fedora Server, downloaded from inside the app.", icon: Icons.download, tint: Palette.hex(0x28a745), left: true, top: 710, at: 48.75),
    TileSpec(title: "Keep it quiet", body: "Cap its network, or keep it on the efficiency cores while you work.", icon: Icons.gaugeArc, tint: Palette.hex(0xff2d55), left: false, top: 710, at: 50.0),
  ]
  static let w: CGFloat = 460, h: CGFloat = 196
  static func x(_ s: TileSpec) -> CGFloat { s.left ? 70 : 1390 }
}

/// Maps a flat w×h view, turned `deg` about its vertical centre line and pushed back by `z`,
/// onto the frame with a perspective of `d` px centred on the tile.
func tiltProjection(x: CGFloat, y: CGFloat, w: CGFloat, h: CGFloat, deg: Double, z: Double = 0, scale: Double = 1, d: Double = 900) -> ProjectionTransform {
  let cx = Double(x + w / 2), cy = Double(y + h / 2)
  let cam = Camera(d: d, ox: cx, oy: cy)
  let u = rotY(V3(scale, 0, 0), deg), v = V3(0, scale, 0)
  let o = V3(cx, cy, -z) - u * Double(w / 2) - v * Double(h / 2)
  return Face(o: o, u: u, v: v).projection(cam)
}

struct Tile: View {
  let spec: TileSpec
  let t: Double

  static let title = TStyle(size: 32, weight: 700, tracking: -0.022)
  static let body = TStyle(size: 21, weight: 400, color: Palette.muted, lineHeight: 1.32)

  var body: some View {
    let at = spec.at
    let shape = RoundedRectangle(cornerRadius: 28, style: .continuous)
    let draw = ease(t, at + 0.15, 1.1)
    // the light that crosses it once it has landed
    let lp = prog(t, at + 0.75, 1.2)
    let lightX = -0.3 + 1.6 * Ease.ease(lp)
    let lightA = sin(.pi * lp)
    let needle: Double? = spec.icon == Icons.gaugeArc ? gauge : nil
    return ZStack(alignment: .topLeading) {
      shape.fill(Color.white)
      RadialGradient(colors: [Palette.rgb(0, 113, 227, 0.07 * (0.35 + 0.65 * lightA)), Palette.rgb(0, 113, 227, 0)],
                     center: UnitPoint(x: lp > 0 && lp < 1 ? lightX : 0.5, y: lp > 0 && lp < 1 ? 0.35 : -0.6), startRadius: 0, endRadius: 300 * 0.7)
        .clipShape(shape)
      VStack(alignment: .leading, spacing: 10) {
        HStack(spacing: 14) {
          StrokeIcon(paths: spec.icon, progress: draw, color: spec.tint, needle: needle).frame(width: 34, height: 34)
          Text(spec.title).styled(Tile.title).lineLimit(1).fixedSize()
        }
        Text(spec.body).styled(Tile.body).lineSpacing(Tile.body.size * 0.32 - 4)
          .fixedSize(horizontal: false, vertical: true)
          .frame(width: TileData.w - 64, alignment: .leading)
      }
      .padding(.horizontal, 32).padding(.top, 28)
    }
    .frame(width: TileData.w, height: TileData.h)
    .background(OuterShadow(shape: shape, color: .black.opacity(0.04), y: 1, blur: 2))
    .background(OuterShadow(shape: shape, color: .black.opacity(0.35), y: 18, blur: 40, spread: -32))
  }

  /// Keep it quiet: the needle drops from 80% to 35% of its arc and settles.
  var gauge: Double {
    if t < 50.3125 { return 0.8 }
    let e = Ease.ease(prog(t, 50.3125, 0.6))
    let settle = 0.035 * sin(2 * .pi * (t - 50.9125) / 0.5) * exp(-(t - 50.9125) * 5) * (t > 50.9125 ? 1 : 0)
    return 0.8 - 0.45 * e - settle
  }
}

struct TilesLayer: View {
  let t: Double
  var body: some View {
    Layer {
      ForEach(0..<TileData.all.count, id: \.self) { i in
        tile(i)
      }
    }
  }

  @ViewBuilder func tile(_ i: Int) -> some View {
    let s = TileData.all[i]
    let leave = 51.5625 + Double(i) * 0.078
    if t >= s.at && t < leave + 0.65 {
      let a = In.arrive(t, s.at, springScale: true)
      let q = ease(t, leave, 0.6, Ease.exit)
      let scale = Double(a.scale) * (1 - 0.1 * q)
      Tile(spec: s, t: t)
        .projectionEffect(tiltProjection(x: TileData.x(s), y: s.top + a.dy, w: TileData.w, h: TileData.h,
                                         deg: s.left ? 8 : -8, z: 200 * q, scale: scale))
        .blur(radius: a.blur + 10 * CGFloat(q))
        .opacity(a.opacity * (1 - q))
    }
  }
}

/// aurora.png, picked up from Share with it and dropped onto the Linux window.
struct FileFlight: View {
  let t: Double
  let target: CGPoint
  var body: some View {
    let t0 = 47.8125, t1 = 48.4375
    // it comes out of Share with it's folder icon
    let start = CGPoint(x: 1439, y: 545)
    let lift = ease(t, t0, 0.18)
    let u = prog(t, t0, t1 - t0)
    let e = u < 0.5 ? 4 * u * u * u : 1 - pow(-2 * u + 2, 3) / 2
    let ctrl = CGPoint(x: (start.x + target.x) / 2 + 40, y: min(start.y, target.y) - 200)
    func at(_ s: Double) -> CGPoint {
      let a = 1 - s
      return CGPoint(x: a * a * start.x + 2 * a * s * ctrl.x + s * s * target.x, y: a * a * start.y + 2 * a * s * ctrl.y + s * s * target.y)
    }
    let p = at(e)
    let dt = 1.0 / 120
    let e2 = { (uu: Double) -> Double in let v = clamp01(uu); return v < 0.5 ? 4 * v * v * v : 1 - pow(-2 * v + 2, 3) / 2 }
    let pa = at(e2(u - dt / (t1 - t0))), pb = at(e2(u + dt / (t1 - t0)))
    let vx = Double(pb.x - pa.x) / (2 * dt)
    let tilt = max(-6, min(6, vx / 2200 * 6))
    let drop = ease(t, t1, 0.3)
    let scale = (0.4 + 0.68 * lift) * (1 - 0.4 * drop)
    let appear = ease(t, t0, 0.15)
    return VStack(spacing: 6) {
      AuroraThumb().frame(width: 64, height: 80)
      Text("aurora.png").styled(TStyle(size: 14, weight: 600, color: Palette.ink)).lineLimit(1).fixedSize()
        .padding(.horizontal, 7).padding(.vertical, 2)
        .background(Capsule().fill(Color.white.opacity(0.85)))
    }
    .background(
      RoundedRectangle(cornerRadius: 10).fill(Color.black.opacity(0.18 * lift * (1 - drop))).blur(radius: 14).offset(y: 10 + 14 * CGFloat(lift))
    )
    .rotationEffect(.degrees(tilt))
    .scaleEffect(CGFloat(scale))
    .opacity(appear * (1 - drop))
    .blur(radius: 6 * CGFloat(drop))
    .centered(p.x, p.y)
  }
}

/// The Mac app's Get an Installer sheet, floating in front of the laptop.
struct InstallerSheet: View {
  let t: Double
  static let rows: [(String, String, Color)] = [("D", "Debian", Palette.hex(0xd70751)), ("U", "Ubuntu Server", Palette.hex(0xe95420)), ("F", "Fedora Server", Palette.hex(0x3c6eb4))]

  var body: some View {
    let w: CGFloat = 440, h: CGFloat = 250
    let shape = RoundedRectangle(cornerRadius: 22, style: .continuous)
    let rowH: CGFloat = 54, top: CGFloat = 70
    let steps = [49.375, 49.6875, 50.0]
    // the glider: leading edge on the site's ease, trailing edge on its spring
    var gTop = top, gBot = top + rowH, gOpacity = 0.0
    if t >= steps[0] {
      gOpacity = ease(t, steps[0], 0.25)
      // recompute for the segment in progress (each step starts from the previous rest)
      var curTop = top, curBot = top + rowH
      for k in 1..<steps.count where t >= steps[k] {
        let nTop = top + CGFloat(k) * rowH, nBot = nTop + rowH
        let lead = Ease.ease(prog(t, steps[k], 0.38)), trail = Ease.spring(prog(t, steps[k], 0.6))
        curTop = mixf(nTop - rowH, nTop, trail)
        curBot = mixf(nBot - rowH, nBot, lead)
      }
      gTop = curTop; gBot = curBot
    }
    return ZStack(alignment: .topLeading) {
      shape.fill(LinearGradient(colors: [.white.opacity(0.86), .white.opacity(0.74)], startPoint: .top, endPoint: .bottom))
      GlassRim(shape: shape)
      HStack(spacing: 10) {
        Image(systemName: "arrow.down.circle.fill").font(.system(size: 22, weight: .semibold)).foregroundStyle(Palette.hex(0x28a745))
        Text("Get an Installer").styled(TStyle(size: 22, weight: 680, tracking: -0.015))
      }
      .at(26, 24)
      RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Palette.blue.opacity(0.12))
        .frame(width: w - 28, height: max(0, gBot - gTop))
        .opacity(gOpacity)
        .at(14, gTop)
      ForEach(0..<3, id: \.self) { i in
        let r = InstallerSheet.rows[i]
        HStack(spacing: 14) {
          Circle().fill(r.2).frame(width: 34, height: 34)
            .overlay(Text(r.0).font(Typo.font(17, 720)).foregroundStyle(.white))
          Text(r.1).styled(TStyle(size: 20, weight: 560, tracking: -0.01))
          Spacer()
          Image(systemName: "arrow.down.to.line").font(.system(size: 17, weight: .semibold)).foregroundStyle(Palette.blue)
        }
        .padding(.horizontal, 28)
        .frame(width: w, height: rowH)
        .at(0, top + CGFloat(i) * rowH)
      }
    }
    .frame(width: w, height: h)
    .background(OuterShadow(shape: shape, color: .black.opacity(0.4), y: 22, blur: 50, spread: -18))
  }
}
