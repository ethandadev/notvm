import SwiftUI

// "Look underneath": the site's .lens spec card. It peels off the laptop's screen, its values
// shuffle in, a drop of glass shows the truth underneath, swallows the card, and the card flies
// back into the screen.

enum CardData {
  static let w: CGFloat = 960, h: CGFloat = 568
  static let x: CGFloat = 860, y: CGFloat = 300
  static let labels = ["Maker", "Model", "BIOS", "Drive", "Processor", "systemd-detect-virt"]
  static let machine = ["LENOVO", "ThinkPad X1 Carbon Gen 11", "N3XET52W (1.27)", "Samsung SSD 970 EVO Plus 500GB", "Apple M2 Max", "none"]
  static let truth = ["Apple, actually", "A window on your Mac", "Firmware that comes with notvm", "A file on your Mac", "Your Mac\u{2019}s own chip", "It is one, really"]
  static let rowStart = [15.0, 15.3125, 15.625, 15.9375, 16.25, 16.5625]
  static let pad: CGFloat = 32, rowH: CGFloat = 84

  static let label = TStyle(size: 24, weight: 400, color: Palette.muted)
  static let labelMono = TStyle(size: 22, weight: 400, color: Palette.muted, mono: true)
  static let value = TStyle(size: 29, weight: 650, tracking: -0.02)
  static let valueMono = TStyle(size: 26, weight: 500, mono: true)
}

/// The site's shuffle: two true characters every 28 ms; the rest are random at 60% opacity, and
/// each character that settles fades up to full over 80 ms.
func shuffled(_ text: String, start: Double, t: Double, color: Color, seed: Int) -> Text {
  let chars = Array(text)
  if t < start { return Text("") }
  let step = Int((t - start) / 0.028)
  let shown = min(chars.count, 2 * (step + 1))
  if shown >= chars.count && t - start - Double((chars.count + 1) / 2 - 1) * 0.028 > 0.09 {
    return Text(text).foregroundColor(color)
  }
  let pool = Array("ABCDEFGHKMNPRSTXZ0123456789")
  var out = Text("")
  for (i, c) in chars.enumerated() {
    if i < shown {
      let settledAt = start + Double(i / 2) * 0.028
      let o = 0.6 + 0.4 * clamp01((t - settledAt) / 0.08)
      out = out + Text(String(c)).foregroundColor(color.opacity(o))
    } else if c == " " {
      out = out + Text(" ")
    } else {
      let r = pool[Int(hash01(seed, i, step) * Double(pool.count)) % pool.count]
      out = out + Text(String(r)).foregroundColor(color.opacity(0.6))
    }
  }
  return out
}

/// One face of the card: the machine's (white) or the truth (ink).
struct CardFace: View {
  let truth: Bool
  let t: Double
  /// When false, every row is shown fully (the truth face, and the card on its way back).
  var animated = true

  var body: some View {
    let ink = truth ? Color.white : Palette.ink
    let labelColor = truth ? Color.white.opacity(0.65) : Palette.muted
    let rule = truth ? Color.white.opacity(0.16) : Palette.rule
    let colW = (CardData.w - 2 * CardData.pad - 16)
    let labelW = colW * 2 / 5
    ZStack(alignment: .topLeading) {
      (truth ? Palette.ink : Color.white)
      ForEach(0..<6, id: \.self) { i in
        let start = CardData.rowStart[i]
        let rowO = animated ? ease(t, start, 0.3) : 1
        let y = CardData.pad + CardData.rowH * CGFloat(i)
        let mono = i == 5
        var lab = mono ? CardData.labelMono : CardData.label
        let _ = lab.color = labelColor
        var val = mono && !truth ? CardData.valueMono : CardData.value
        let _ = val.color = ink
        let valueText: Text = (truth || !animated) ? Text(truth ? CardData.truth[i] : CardData.machine[i]).foregroundColor(ink)
          : shuffled(CardData.machine[i], start: start, t: t, color: ink, seed: 31 * i + 7)
        ZStack(alignment: .topLeading) {
          Line(text: CardData.labels[i], style: lab, x: CardData.pad, baseline: y + CardData.rowH / 2 + lab.size * 0.36)
          valueText.font(val.font).tracking(val.tracking * val.size).lineLimit(1).fixedSize()
            .frame(width: 0, height: 0, alignment: .topLeading)
            .offset(x: CardData.pad + labelW + 16, y: y + CardData.rowH / 2 + val.size * 0.36 - val.ascent)
        }
        .opacity(rowO)
        .offset(y: animated ? 8 * CGFloat(1 - rowO) : 0)
        if i < 5 {
          let draw = animated ? ease(t, start + 0.05, 0.5) : 1
          Rectangle().fill(rule).frame(width: (CardData.w - 2 * CardData.pad) * CGFloat(draw), height: 1)
            .at(CardData.pad, y + CardData.rowH - 0.5)
        }
      }
    }
    .frame(width: CardData.w, height: CardData.h, alignment: .topLeading)
  }
}

/// The droplet's state at t, in card coordinates.
struct Drop {
  var x: Double, y: Double, rx: Double, ry: Double, r: Double, zoom: Double, rim: Double

  static let rest = 140.0

  static func at(_ t: Double) -> Drop? {
    if t < 17.5 { return nil }
    let w = Double(CardData.w), h = Double(CardData.h)
    let sweep = { (time: Double) -> (Double, Double) in
      let s = clamp01((time - 17.5) / 2.2)
      return (w * (0.2 + 0.65 * s), h * (0.5 + 0.2 * sin(2 * .pi * s)))
    }
    let (x0, y0) = sweep(17.5)
    let px = springFollow(t, start: 17.5, from: x0, stiffness: 210, damping: 26) { sweep($0).0 }
    let py = springFollow(t, start: 17.5, from: y0, stiffness: 210, damping: 26) { sweep($0).1 }
    // the radius springs to 140, then to cover the whole card at 20.0
    let big = hypot(w, h) * 1.05
    var r: Double
    if t < 20.0 { r = springValue(t, start: 17.5, from: 0, to: rest, stiffness: 150, damping: 19) }
    else {
      let s = springState(20.0, start: 17.5, from: 0, to: rest, stiffness: 150, damping: 19)
      r = springValue(t, start: 20.0, from: s.x, to: big, stiffness: 150, damping: 19, velocity: s.v)
    }
    r = max(0, r)
    let sx = min(0.14, abs(px.v) / 8000), sy = min(0.14, abs(py.v) / 8000)
    let rx = r * (1 + sx - sy * 0.6), ry = r * (1 + sy - sx * 0.6)
    let zoom = 1 + 0.12 * max(0, 1 - max(0, r - rest) / rest)
    let rim = r < 4 ? 0 : max(0, 1 - max(0, r - rest) / rest) * clamp01((r - 4) / 20)
    return Drop(x: px.x, y: py.x, rx: rx, ry: ry, r: r, zoom: zoom, rim: rim)
  }
}

/// The droplet's rim and specular, drawn over the card.
struct DropRim: View {
  let d: Drop
  var body: some View {
    let w = CGFloat(2 * d.rx), h = CGFloat(2 * d.ry)
    let e = Ellipse()
    ZStack {
      InsetShadow(shape: e, color: .white.opacity(0.9), y: 1.5, blur: 1)
      InsetShadow(shape: e, color: .white.opacity(0.55), y: -1, blur: 1)
      InsetShadow(shape: e, color: .white.opacity(0.28), blur: 18)
      InsetShadow(shape: e, color: Palette.rgb(80, 170, 255, 0.7), x: 8, blur: 18, spread: -8)
      InsetShadow(shape: e, color: Palette.rgb(255, 90, 170, 0.7), x: -8, blur: 18, spread: -8)
      e.stroke(Color.black.opacity(0.18), lineWidth: 0.5)
      Ellipse().fill(Color.white.opacity(0.22)).frame(width: w * 0.36, height: h * 0.17).blur(radius: 7)
        .rotationEffect(.degrees(-24))
        .offset(x: -w * 0.5 + w * 0.17 + w * 0.18, y: -h * 0.5 + h * 0.09 + h * 0.085)
    }
    .frame(width: w, height: h)
    .background(OuterShadow(shape: e, color: .black.opacity(0.55), y: 24, blur: 46, spread: -20).mask(
      Rectangle().fill(Color.black).padding(-200).overlay(e.fill(Color.black).blendMode(.destinationOut)).compositingGroup()))
    .opacity(d.rim)
  }
}

/// The whole card at time t, in its own 960x568 coordinates.
struct CardContent: View {
  let t: Double
  var showTruthOnly = false

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: 28, style: .continuous)
    ZStack(alignment: .topLeading) {
      if showTruthOnly {
        CardFace(truth: true, t: t, animated: false)
      } else {
        CardFace(truth: false, t: t)
        if let d = Drop.at(t), d.r >= 1 {
          let ax = CGFloat(d.x) / CardData.w, ay = CGFloat(d.y) / CardData.h
          CardFace(truth: true, t: t, animated: false)
            .scaleEffect(CGFloat(d.zoom), anchor: UnitPoint(x: ax, y: ay))
            .mask(EllipseAt(cx: CGFloat(d.x), cy: CGFloat(d.y), rx: CGFloat(d.rx), ry: CGFloat(d.ry)))
          if d.rim > 0.001 {
            DropRim(d: d).centered(CGFloat(d.x), CGFloat(d.y))
          }
        }
      }
    }
    .frame(width: CardData.w, height: CardData.h, alignment: .topLeading)
    .clipShape(shape)
  }
}

/// The card in the frame: lifting off the screen, resting, and flying back.
struct CardLayer: View {
  let t: Double
  let rig: Rig

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: 28, style: .continuous)
    let flat = PlanePose(center: V3(Double(CardData.x + CardData.w / 2), Double(CardData.y + CardData.h / 2), 0), rot: .identity, scale: 1)
    // where it sits on the screen: centred, 60% of the screen's width
    let sf = rig.screen
    let onScreen0 = PlanePose.of(sf, w: Mac.screenW, h: Mac.screenH)
    let onScreen = PlanePose(center: onScreen0.center, rot: onScreen0.rot, scale: onScreen0.scale * Mac.screenW * 0.6 / Double(CardData.w))
    var pose = flat
    var opacity = 1.0
    var lifted = 1.0
    var returning = false
    if t < 13.75 {
      let m = span(t, 12.5, 13.75)
      let g = Ease.spring(prog(t, 12.5, 1.25))
      pose = PlanePose.lerp(onScreen, flat, move: m, turn: m, grow: g)
      opacity = ease(t, 12.5, 0.15)
      lifted = m
    } else if t >= 21.875 {
      let m = span(t, 21.875, 22.8125)
      pose = PlanePose.lerp(flat, onScreen, move: m, turn: m, grow: m)
      opacity = 1 - clamp01((t - 22.6125) / 0.2)
      lifted = 1 - m
      returning = true
    }
    let face = pose.face(w: Double(CardData.w), h: Double(CardData.h))
    let isFlat = t >= 13.75 && t < 21.875
    return Group {
      if opacity > 0.001 {
        ZStack(alignment: .topLeading) {
          if isFlat {
            shadow(shape, lifted: 1).at(CardData.x, CardData.y)
            CardContent(t: t).at(CardData.x, CardData.y)
          } else {
            shadow(shape, lifted: lifted)
              .frame(width: CardData.w, height: CardData.h)
              .projectionEffect(face.projection(rig.cam))
            CardContent(t: t, showTruthOnly: returning)
              .projectionEffect(face.projection(rig.cam))
          }
        }
        .opacity(opacity)
      }
    }
  }

  func shadow(_ shape: RoundedRectangle, lifted: Double) -> some View {
    OuterShadow(shape: shape, color: .black.opacity(0.4 * lifted), y: CGFloat(40 * lifted), blur: CGFloat(80 * lifted), spread: CGFloat(-50 * lifted))
      .frame(width: CardData.w, height: CardData.h)
  }
}
