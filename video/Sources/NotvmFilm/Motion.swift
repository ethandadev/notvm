import SwiftUI

// The site's own motions, as functions of time: FADE-UP, FADE-OUT, RISE, SINK, ARRIVE, the
// caption pill and BLUR-SWAP. None of them ever appears or vanishes within a frame.

/// How something looks while it comes and goes.
struct Look: Sendable {
  var opacity: Double = 1
  var dx: CGFloat = 0
  var dy: CGFloat = 0
  var blur: CGFloat = 0
  var scale: CGFloat = 1
  var visible: Bool { opacity > 0.001 }

  static let hidden = Look(opacity: 0)

  func then(_ o: Look) -> Look {
    Look(opacity: opacity * o.opacity, dx: dx + o.dx, dy: dy + o.dy, blur: blur + o.blur, scale: scale * o.scale)
  }
}

enum In {
  /// .rise: opacity 0, y +18 and blur 8, over 1 s on the site's ease.
  static func fadeUp(_ t: Double, _ at: Double, duration: Double = 1.0, distance: CGFloat = 18, blur: CGFloat = 8) -> Look {
    if t < at { return .hidden }
    let p = ease(t, at, duration)
    let o = clamp01((t - at) / duration)
    return Look(opacity: Ease.ease(o), dy: distance * CGFloat(1 - p), blur: blur * CGFloat(1 - p))
  }

  /// Caption pill: opacity 0, y +24, scale .96, blur 10 over 0.6 s.
  static func caption(_ t: Double, _ at: Double) -> Look {
    if t < at { return .hidden }
    let p = ease(t, at, 0.6)
    let o = Ease.ease(clamp01((t - at) / 0.45))
    return Look(opacity: o, dy: 24 * CGFloat(1 - p), blur: 10 * CGFloat(1 - p), scale: 0.96 + 0.04 * CGFloat(p))
  }

  /// .reveal: opacity and blur over 0.8 s, transform over 0.9 s, plus a springy settle on scale.
  static func arrive(_ t: Double, _ at: Double, springScale: Bool = false) -> Look {
    if t < at { return .hidden }
    let o = ease(t, at, 0.8)
    let m = ease(t, at, 0.9)
    let s = springScale ? 0.98 + 0.02 * CGFloat(Ease.spring(prog(t, at, 0.9))) : 0.98 + 0.02 * CGFloat(m)
    return Look(opacity: o, dy: 40 * CGFloat(1 - m), blur: 10 * CGFloat(1 - o), scale: s)
  }

  /// Rises on the overshooting spring: y +80 and blur 10 over 0.7 s.
  static func pop(_ t: Double, _ at: Double, distance: CGFloat = 80, duration: Double = 0.7) -> Look {
    if t < at { return .hidden }
    let p = Ease.spring(prog(t, at, duration))
    let o = Ease.ease(prog(t, at, duration * 0.6))
    return Look(opacity: o, dy: distance * CGFloat(1 - p), blur: 10 * CGFloat(1 - Ease.ease(prog(t, at, duration))))
  }
}

enum Out {
  /// FADE-OUT: opacity to 0, y to -12, blur to 8, over 0.45 s.
  static func fade(_ t: Double, _ at: Double, duration: Double = 0.45, distance: CGFloat = 12, blur: CGFloat = 8) -> Look {
    if t <= at { return Look() }
    let p = ease(t, at, duration, Ease.exit)
    return Look(opacity: 1 - p, dy: -distance * CGFloat(p), blur: blur * CGFloat(p))
  }

  /// The caption pill leaving: the reverse of its entrance, over 0.45 s.
  static func caption(_ t: Double, _ at: Double) -> Look {
    if t <= at { return Look() }
    let p = ease(t, at, 0.45, Ease.exit)
    return Look(opacity: 1 - p, dy: 24 * CGFloat(p), blur: 10 * CGFloat(p), scale: 1 - 0.04 * CGFloat(p))
  }

  /// Tiles and cards leaving: scale down, blur, fade.
  static func away(_ t: Double, _ at: Double, duration: Double = 0.6, scale: CGFloat = 0.82) -> Look {
    if t <= at { return Look() }
    let p = ease(t, at, duration, Ease.exit)
    return Look(opacity: 1 - p, blur: 10 * CGFloat(p), scale: 1 - (1 - scale) * CGFloat(p))
  }

  /// Sinks 40 px and blurs out.
  static func sink(_ t: Double, _ at: Double, duration: Double = 0.4) -> Look {
    if t <= at { return Look() }
    let p = ease(t, at, duration, Ease.exit)
    return Look(opacity: 1 - p, dy: 40 * CGFloat(p), blur: 10 * CGFloat(p))
  }
}

/// Fade in at `a` and out at `b` with the standard pair.
func fadeUpOut(_ t: Double, _ a: Double, _ b: Double?) -> Look {
  var l = In.fadeUp(t, a)
  if let b { l = l.then(Out.fade(t, b)) }
  return l
}

extension View {
  func look(_ l: Look) -> some View {
    self.blur(radius: l.blur)
      .scaleEffect(l.scale)
      .offset(x: l.dx, y: l.dy)
      .opacity(l.opacity)
  }

  @ViewBuilder func shown(_ l: Look) -> some View {
    if l.visible { self.look(l) }
  }
}

/// RISE and SINK: a headline line whose glyphs come up from below a clip box with a slight
/// rotation, and leave upward the same way.
struct RiseLine: View {
  let text: String
  let style: TStyle
  let x: CGFloat
  let baseline: CGFloat
  var anchor: Anchor = .leading
  let t: Double
  let rise: Double
  var sink: Double? = nil
  var shadow: Bool = false

  var body: some View {
    let em = style.size
    // The line box of the site's h1 (line-height .98 plus its padding), measured from the baseline.
    let top = baseline - 0.86 * em
    let bottom = baseline + 0.22 * em
    let boxH = bottom - top
    var dy: CGFloat = 0, rot = 0.0, opacity = 1.0
    if t < rise { dy = 1.05 * 0.98 * em; rot = 3 } else {
      let p = ease(t, rise, 1.1)
      dy = 1.05 * 0.98 * em * CGFloat(1 - p)
      rot = 3 * (1 - p)
    }
    if let s = sink, t > s {
      let q = ease(t, s, 0.6, Ease.sink)
      dy = -1.05 * 0.98 * em * CGFloat(q)
      rot = -3 * q
      opacity = 1 - clamp01((t - s - 0.3) / 0.3)
    }
    let visible = t >= rise && opacity > 0.001
    return Group {
      if visible {
        Text(text).styled(style).lineLimit(1).fixedSize()
          .shadow(color: .black.opacity(shadow ? 0.45 : 0), radius: shadow ? 6 : 0, y: shadow ? 1 : 0)
          .frame(width: 0, height: 0, alignment: anchor.alignment)
          .offset(x: x, y: baseline - style.ascent - top)
          .frame(width: Frame.w, height: boxH, alignment: .topLeading)
          .offset(y: dy)
          .rotationEffect(.degrees(rot), anchor: UnitPoint(x: x / Frame.w, y: 0.5))
          .frame(width: Frame.w, height: boxH, alignment: .topLeading)
          .clipped()
          .opacity(opacity)
          .offset(y: top)
      }
    }
  }
}

/// A text that changes by blurring out and the new one fading up, as the site's captions do.
struct Swap {
  let texts: [String]
  let times: [Double]     // when each text after the first takes over

  /// (old index, old look, new index, new look, progress of the container's width spring)
  func state(_ t: Double) -> (Int, Look, Int, Look, Double) {
    var i = 0
    for (k, at) in times.enumerated() where t >= at { i = k + 1 }
    if i == 0 { return (0, Look(opacity: 0), 0, Look(), 1) }
    let at = times[i - 1]
    let old = Out.fade(t, at, duration: 0.3)
    let new = In.fadeUp(t, at + 0.15, duration: 0.45, distance: 12, blur: 8)
    let w = Ease.spring(prog(t, at, 0.5))
    return (i - 1, old, i, new, w)
  }
}

/// RISE and SINK for any content whose first baseline is at `baseline`: `ascent` is the
/// distance from the content's top to that baseline, `em` its type size.
struct RiseBox<Content: View>: View {
  let em: CGFloat
  let ascent: CGFloat
  let x: CGFloat
  let baseline: CGFloat
  var anchor: Anchor = .center
  let t: Double
  let rise: Double
  var sink: Double? = nil
  @ViewBuilder var content: Content

  var body: some View {
    let top = baseline - 0.86 * em
    let bottom = baseline + 0.22 * em
    let boxH = bottom - top
    var dy: CGFloat = 0, rot = 0.0, opacity = 1.0
    let p = ease(t, rise, 1.1)
    dy = 1.05 * 0.98 * em * CGFloat(1 - p)
    rot = 3 * (1 - p)
    if let s = sink, t > s {
      let q = ease(t, s, 0.6, Ease.sink)
      dy = -1.05 * 0.98 * em * CGFloat(q)
      rot = -3 * q
      opacity = 1 - clamp01((t - s - 0.3) / 0.3)
    }
    let visible = t >= rise && opacity > 0.001
    return Group {
      if visible {
        content.fixedSize()
          .frame(width: 0, height: 0, alignment: anchor.alignment)
          .offset(x: x, y: baseline - ascent - top)
          .frame(width: Frame.w, height: boxH, alignment: .topLeading)
          .offset(y: dy)
          .rotationEffect(.degrees(rot), anchor: UnitPoint(x: x / Frame.w, y: 0.5))
          .frame(width: Frame.w, height: boxH, alignment: .topLeading)
          .clipped()
          .opacity(opacity)
          .offset(y: top)
      }
    }
  }
}
