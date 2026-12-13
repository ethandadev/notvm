import SwiftUI

// The whole film as one view of t: paper and aurora, the finale panel, the laptop and its
// screen, and every shot's words and props on top.

enum Shutter {
  /// How many subframes to blend for the frame at t: 4 while the laptop or a flying prop crosses
  /// the frame faster than about 600 px/s, otherwise 1.
  static func subframes(_ t: Double) -> Int {
    if (12.5...13.75).contains(t) || (21.875...22.8125).contains(t) || (47.8125...48.4375).contains(t) { return 4 }
    // the push into the screen and the pull back out: the bezel crosses the frame's edges fast
    if (28.4...30.0).contains(t) || (32.5...33.7).contains(t) { return 4 }
    let h = 1.0 / 120
    let a = Rig(pose(t - h)), b = Rig(pose(t + h))
    var v = 0.0
    for (x, y) in [(0.0, 0.0), (Mac.screenW, 0.0), (0.0, Mac.screenH), (Mac.screenW, Mac.screenH)] {
      let p = a.cam.project(a.lidFront.point(x + Mac.screenX, y + Mac.screenY))
      let q = b.cam.project(b.lidFront.point(x + Mac.screenX, y + Mac.screenY))
      v = max(v, hypot(q.x - p.x, q.y - p.y) / (2 * h))
    }
    // while the screen fills the frame, its corners are far outside it; judge by the centre
    if t > 29.0 && t < 33.5 {
      let p = a.cam.project(a.lidFront.point(Mac.screenX + Mac.screenW / 2, Mac.screenY + Mac.screenH * 0.8))
      let q = b.cam.project(b.lidFront.point(Mac.screenX + Mac.screenW / 2, Mac.screenY + Mac.screenH * 0.8))
      v = hypot(q.x - p.x, q.y - p.y) / (2 * h) * 2.5
    }
    return v > 600 ? 4 : 1
  }
}

/// How strong the paper's aurora is at t (1 = the site's 0.5 alpha).
func auroraStrength(_ t: Double) -> Double {
  var s = ease(t, 0, 2.2)
  s *= 1 - span(t, 29.3, 30.0) * (1 - span(t, 32.5, 34.375))
  s *= 1 - 0.2 * span(t, 37.5, 38.6) * (1 - span(t, 40.0, 40.75))
  s *= 1 - finaleGone(t)
  return s
}

@MainActor func macLook(_ t: Double, _ rig: Rig) -> MacLook {
  var l = MacLook()
  let p = rig.pose
  // arrives from nothing on bare paper, leaves the same way
  let inn = ease(t, 0, 1.4)
  let out = ease(t, 68.125, 1.25, Ease.exit)
  l.opacity = inn * (1 - out)
  l.blur = 8 * CGFloat(1 - inn) + 12 * CGFloat(out)
  l.shadowAlpha = inn
  // sleep light
  var sleep = 0.0
  let breathe = { (peak: Double) -> Double in 0.625 + 0.375 * cos(2 * .pi * (t - peak) / 3) }
  if t < 2.9 { sleep = breathe(1.25) * (1 - ease(t, 2.5, 0.4, Ease.exit)) * inn }
  else if t >= 36.25 && t < 40.2 { sleep = breathe(37.75) * ease(t, 36.25, 0.5) * (1 - ease(t, 40.0, 0.15, Ease.exit)) }
  else if t >= 67.5 { sleep = sin(.pi * clamp01((t - 67.5) / 1.5)) * (1 - out) }
  l.sleep = sleep
  // the screen: off until the backlight comes on, then lit as the lid is open
  let lidOpen = max(0, cos(p.lid * .pi / 180))
  l.brightness = lidOpen
  // the glare slides from the top left to the centre as the lid rises
  let lift = span(t, 2.5, 3.9)
  var gx = 0.12 + 0.2 * lift - p.yaw / 140
  var gy = -0.15 + 0.2 * lift
  if t >= 60 {
    // follows the highlight sliding over the pane below
    let h = Ease.ease(prog(t, 58.75, 4.0))
    gx = 0.1 + 0.8 * h; gy = 0.1
  }
  l.glare = CGPoint(x: gx, y: gy)
  l.glareAlpha = 0.16 * (t < 3.0 ? lift : 1)
  l.tint = ease(t, 57.5, 1.25)
  // during the push the screen's corners square off, so no bezel shows in the frame's corners
  let full = span(t, 28.6, 29.8) * (1 - span(t, 32.5, 33.4))
  l.screenRadius = Mac.screenW * 0.01 * CGFloat(1 - full)
  return l
}

struct Film: View {
  let t: Double

  var body: some View {
    let p = pose(t)
    let rig = Rig(p)
    let look = macLook(t, rig)
    let px = CGFloat(Mac.screenW / max(1, rig.screenWidthOnFrame))
    ZStack(alignment: .topLeading) {
      Palette.paper
      PaperAurora(t: t, strength: auroraStrength(t))
      if t >= 57.5 { FinalePanel(t: t, screenRect: rig.screenBounds) }
      if t >= 58.75 && t < 69.2 { PaneBackdrop(t: t) }
      if look.opacity > 0.001 {
        Laptop(rig: rig, look: look) { ScreenView(t: t, px: px) }
      }
      Words(t: t)
      if t >= 12.5 && t < 22.9 { CardLayer(t: t, rig: rig) }
      if t >= 24.9 && t < 28.2 { DiveKeys(t: t) }
      if t >= 30 && t < 33.1 { ImmersiveCaption(t: t) }
      if t >= 34.3 && t < 42.8 { Nap(t: t) }
      if t >= 43.7 && t < 52.3 { TilesLayer(t: t) }
      if t >= 47.7 && t < 48.8 {
        let s = LinuxLayout.slot
        FileFlight(t: t, target: rig.screenPoint(Double(s.midX), Double(s.minY + 45)))
      }
      if t >= 49.0 && t < 50.8 { Sheet(t: t) }
      if t >= 53.1 && t < 57.6 { ChartLayer(t: t) }
      if t >= 58.75 && t < 69.2 { FinalePane(t: t) }
      if t >= 60 && t < 69.2 { FinaleWords(t: t) }
    }
    .frame(width: Frame.w, height: Frame.h, alignment: .topLeading)
    .clipped()
  }
}

// MARK: - Words

let h2Style = TStyle(size: 96, weight: 720, tracking: -0.04)
let subStyle = TStyle(size: 28, weight: 400, color: Palette.muted, lineHeight: 1.4)
let fineStyle = TStyle(size: 22, weight: 400, color: Palette.muted, lineHeight: 1.45)

struct Words: View {
  let t: Double

  var body: some View {
    ZStack(alignment: .topLeading) {
      if t < 3.7 { Wordmark(t: t) }
      if t >= 3.7 && t < 7.8 {
        let head = TStyle(size: 120, weight: 750, tracking: -0.05)
        RiseLine(text: "It thinks it\u{2019}s", style: head, x: 1050, baseline: 430, t: t, rise: 3.75, sink: 6.875)
        RiseLine(text: "a laptop.", style: head, x: 1050, baseline: 548, t: t, rise: 3.906, sink: 7.031)
      }
      if t >= 5.6 && t < 7.5 {
        Para(text: "Linux and Windows on your Mac, in a virtual machine that tries not to look like one.",
             style: TStyle(size: 36, weight: 400, color: Palette.lede, lineHeight: 1.4), x: 1050, baseline: 600 + 38, width: 760)
          .look(fadeUpOut(t, 5.625, 6.9375))
      }
      if t >= 8.1 && t < 9.9 {
        CaptionPill(texts: ["A second computer, inside your Mac."], swaps: [], t: t, x: 960, y: 975, enter: 8.125, leave: 9.375)
      }
      if t >= 9.6 && t < 12.8 { Statement(t: t) }
      if t >= 13.7 && t < 22.5 {
        RiseLine(text: "Look underneath.", style: h2Style, x: 860, baseline: 215, t: t, rise: 13.75)
          .opacity(Out.fade(t, 21.875).opacity).blur(radius: Out.fade(t, 21.875).blur)
        Line(text: "On the surface is what the machine believes.", style: subStyle, x: 860, baseline: 268)
          .look(fadeUpOut(t, 14.375, 21.875))
      }
      if t >= 20.6 && t < 22.5 {
        Para(text: "The chip itself still identifies as Apple\u{2019}s. Shown for a text-mode Linux; a desktop adds a display adapter that the machine can tell is virtual.",
             style: fineStyle, x: 860, baseline: 900 + 24, width: 960)
          .look(fadeUpOut(t, 20.625, 21.875))
      }
      if t >= 23.1 && t < 25.2 {
        CaptionPill(texts: ["It can run Linux or Windows 11."], swaps: [], t: t, x: 960, y: 975, enter: 23.125, leave: 24.6875)
      }
      if t >= 25.0 && t < 28.2 {
        RiseLine(text: "Dive in.", style: h2Style, x: 960, baseline: 160, anchor: .center, t: t, rise: 25.0, sink: 27.5)
      }
      if t >= 33.75 && t < 42.9 {
        RiseLine(text: "Pick up where you left off.", style: h2Style, x: 960, baseline: 140, anchor: .center, t: t, rise: 33.75, sink: 42.1875)
      }
      if t >= 42.5 && t < 52.6 {
        RiseLine(text: "Made to live in.", style: h2Style, x: 960, baseline: 170, anchor: .center, t: t, rise: 42.5, sink: 51.875)
      }
      if t >= 52.5 && t < 57.6 {
        RiseLine(text: "Quick on its feet.", style: h2Style, x: 720, baseline: 190, t: t, rise: 52.5, sink: 56.875)
        Line(text: "The same Linux on the same M3 Max. A longer bar is faster.", style: subStyle, x: 720, baseline: 250)
          .look(fadeUpOut(t, 52.8125, 56.875))
        Para(text: "4 cores and 4 GiB, median of three runs. Flushed writes are slower on purpose, so files survive if the Mac crashes.",
             style: fineStyle, x: 720, baseline: 780 + 24, width: 1100)
          .look(fadeUpOut(t, 55.0, 56.875))
      }
    }
    .frame(width: Frame.w, height: Frame.h, alignment: .topLeading)
  }
}

struct Wordmark: View {
  let t: Double
  var body: some View {
    // leaves on the bar 2 downbeat, before the opening lid reaches it
    let look = fadeUpOut(t, 0.625, 2.5)
    let name = TStyle(size: 48, weight: 650, tracking: -0.02)
    return HStack(spacing: 14) {
      AppIcon(size: 56)
      Text("notvm").styled(name).fixedSize()
    }
    .look(look)
    .centered(960, 300)
  }
}

/// "No guest tools. No agent. / Nothing to install inside." lit word by word.
struct Statement: View {
  let t: Double
  static let style = TStyle(size: 68, weight: 700, tracking: -0.035)
  static let lines = [["No", "guest", "tools.", "No", "agent."], ["Nothing", "to", "install", "inside."]]
  static let times = [[10.0, 10.156, 10.3125, 10.625, 10.781], [11.25, 11.406, 11.5625, 11.719]]
  static let baselines: [CGFloat] = [150, 228]

  var body: some View {
    let st = Statement.style
    let space = st.width("a a") - st.width("aa")
    return ZStack(alignment: .topLeading) {
      ForEach(0..<2, id: \.self) { li in
        let words = Statement.lines[li]
        let widths = words.map { st.width($0) }
        let total = widths.reduce(0, +) + space * CGFloat(words.count - 1)
        ForEach(0..<words.count, id: \.self) { wi in
          let x = 960 - total / 2 + widths[0..<wi].reduce(0, +) + space * CGFloat(wi)
          let index = (li == 0 ? 0 : 5) + wi
          let lit = ease(t, Statement.times[li][wi], 0.35)
          let o = 0.12 * ease(t, 9.6, 0.4) + 0.88 * lit
          let out = Out.fade(t, 12.1875 + 0.03 * Double(index))
          Line(text: words[wi], style: st, x: x, baseline: Statement.baselines[li])
            .offset(y: 6 * CGFloat(1 - lit))
            .opacity(o)
            .look(out)
        }
      }
    }
  }
}

// MARK: - Dive in

struct DiveKeys: View {
  let t: Double
  var body: some View {
    let labels = ["\u{2303}", "\u{2325}", "\u{21A9}"]
    let rises = [25.0, 25.156, 25.3125]
    let presses = [25.625, 26.25, 26.875]
    return ZStack(alignment: .topLeading) {
      ForEach(0..<3, id: \.self) { i in
        let look = In.pop(t, rises[i]).then(Out.sink(t, 27.5 + 0.05 * Double(i)))
        let pr = press(t, at: presses[i])
        let glow = t >= presses[i] ? 1 - ease(t, presses[i] + 0.05, 0.6) : 0
        let hl = prog(t, rises[i] + 0.3, 2.2)
        if look.visible {
          Keycap(label: labels[i], press: pr, glow: glow, highlight: hl > 0 && hl < 1 ? CGFloat(-0.4 + 1.8 * Ease.ease(hl)) : nil)
            .look(look)
            .centered(960 + CGFloat(i - 1) * 160, 965)
        }
      }
    }
  }
}

struct ImmersiveCaption: View {
  let t: Double
  var body: some View {
    let texts = ["And it can fill your whole screen.", "The whole keyboard too, \u{2318}Tab included."]
    let out = Out.fade(t, 32.5, duration: 0.45)
    let pillW = CaptionPill.style.width(texts[1]) + 80
    let keysX = 960 + pillW / 2 + 28
    return ZStack(alignment: .topLeading) {
      CaptionPill(texts: texts, swaps: [31.5625], t: t, x: 960, y: 860, enter: 30.3125, leave: nil)
        .look(out)
      if t >= 31.719 {
        let look = In.fadeUp(t, 31.719, duration: 0.6).then(out)
        HStack(spacing: 14) {
          Keycap(label: "\u{2318}", width: 84, height: 84, radius: 18, glyph: 40, press: press(t, at: 31.875), glow: t >= 31.875 ? 1 - ease(t, 31.9, 0.6) : 0)
          Keycap(label: "Tab", width: 120, height: 84, radius: 18, glyph: 30, press: press(t, at: 32.031), glow: t >= 32.031 ? 1 - ease(t, 32.06, 0.6) : 0)
        }
        .look(look)
        .at(keysX, 860 - 42)
      }
    }
  }
}

// MARK: - Suspend and resume

struct Nap: View {
  let t: Double
  var body: some View {
    let shift = -330 * CGFloat(ease(t, 40.3125, 0.9))
    let leave = Out.fade(t, 42.1875)
    let buttonLook = In.fadeUp(t, 34.375).then(leave)
    let statusLook = In.fadeUp(t, 34.531).then(leave)
    let pr = max(press(t, at: 35.0, back: 0.4), press(t, at: 39.375, back: 0.4))
    let status = ["Running.", "Suspended. It\u{2019}s no longer using your Mac\u{2019}s memory.", "Running again, right where you left off."]
    return ZStack(alignment: .topLeading) {
      if buttonLook.visible {
        SiteButton(labels: ["Suspend", "Resume", "Suspend"], swaps: [35.0, 40.0], t: t, press: pr)
          .look(buttonLook)
          .centered(960 + shift, 840)
      }
      if statusLook.visible {
        SwapLine(texts: status, swaps: [35.3125, 40.0], t: t, style: TStyle(size: 32, weight: 600, tracking: -0.01), x: 960 + shift, baseline: 935)
          .look(statusLook)
      }
      if t >= 40.6 {
        Stat(t: t)
        Para(text: "Measured on an M3 Max: an idle machine resumes in 0.4 seconds, one using 2 GB in 1.2.",
             style: TStyle(size: 28, weight: 400, color: Palette.muted, lineHeight: 1.4), x: 1440, baseline: 700, width: 640, anchor: .center)
          .look(fadeUpOut(t, 40.9375, 42.1875))
      }
    }
  }
}

/// "0.4 s", counting up with rolling digits.
struct Stat: View {
  let t: Double
  var body: some View {
    let style = TStyle(size: 180, weight: 750, tracking: -0.05)
    let start = 40.625
    let v = 0.4 * cubicOut(prog(t, start, 0.5))
    let d = min(4, Int((v * 10 + 1e-9).rounded(.down)))
    // when the digit last changed
    let crossings = [0.0, 0.0914, 0.2063, 0.37, 1.0].map { start + 0.5 * $0 }
    let changed = crossings[d]
    let f = d == 0 ? 1 : clamp01((t - changed) / 0.07)
    let font = Typo.font(180, 750)
    let digit = { (n: Int) -> Text in Text("\(n)").font(font) }
    let leave = Out.fade(t, 42.1875)
    return RiseBox(em: 180, ascent: style.ascent, x: 1440, baseline: 600, anchor: .center, t: t, rise: start) {
      HStack(alignment: .firstTextBaseline, spacing: 0) {
        Text("0.").font(font)
        ZStack {
          if d > 0 && f < 1 { digit(d - 1).offset(y: -6 * CGFloat(f)).opacity(1 - f) }
          digit(d).offset(y: 6 * CGFloat(1 - f)).opacity(f)
        }
        Text(" s").font(font)
      }
      .monospacedDigit()
      .tracking(-0.05 * 180)
      .foregroundStyle(Palette.ink)
    }
    .look(leave)
  }
}

// MARK: - The installer sheet

struct Sheet: View {
  let t: Double
  var body: some View {
    let s = Ease.spring(prog(t, 49.0625, 0.6))
    let o = Ease.ease(prog(t, 49.0625, 0.35))
    let out = Out.fade(t, 50.3125)
    return InstallerSheet(t: t)
      .scaleEffect(0.9 + 0.1 * CGFloat(s))
      .offset(y: 30 * CGFloat(1 - s))
      .blur(radius: 8 * CGFloat(1 - o))
      .opacity(o)
      .look(out)
      .centered(960, 790)
  }
}
