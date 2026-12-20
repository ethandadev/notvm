import AppKit

// The timeline, and the few helpers every shot uses. Picture and sound read the same times.

/// When things happen, in seconds on the 120 BPM grid (a beat is 0.5 s).
enum At {
  // this is not a laptop
  static let this = 0.0, isWord = 0.5, not = 1.0, strike = 1.22
  static let aLaptop = 1.75, leave = 2.22, shrink = 2.36, open = 2.52, wake = 3.0, lights = 3.45
  // it just thinks it is
  static let drop = 4.0, linux = 6.0, windows = 6.5, silicon = 7.0
  // inside, it's a ...
  static let inside = 8.0, names = [8.0, 8.75, 9.0, 9.25, 9.5], custom = 9.75, typeFrom = 9.8, typeTo = 10.3
  // systemd-detect-virt
  static let command = 11.0, typed = 11.68, enter = 11.75, none = 12.0, noneNote = 12.25, noneSweep = 13.0
  // close it
  static let close = 14.0, shut = 14.75, slam = 15.0, resume = 16.0, counted = 16.4, still = 16.5, idle = 16.75
  // go ahead, break it: shut it down, snapshot the disk, break it, shut it down, go back, boot
  static let goAhead = 18.0, breakIt = 18.5, powerOff = 19.0, snapshot = 19.5, broke = 20.0, powerOff2 = 20.5
  static let goBack = 21.0, landed = 21.3, boot = 21.5, clone = 22.0, clone3 = 22.25, clone9 = 22.5
  // immersive
  static let keys = [23.0, 23.25, 23.5], press = 23.75, immersive = 24.0, zoomFrom = 24.12, full = 24.5, cmdTab = 24.75
  // the app
  static let app = 25.5
  // what else it does
  static let palette = 28.5, timeline = 31.0, suspend = 33.5
  // speed
  static let reads = 36.0, disk = 37.0, writes = 38.0, slower = 39.0, purpose = 39.5, safe = 40.0
  // made
  static let scratch = 41.5, words = [41.5, 41.75, 42.0], rust = 42.5, free = 43.0, openSource = 43.5
  // everything
  static let bento = 44.0, tileStep = 0.125, bentoSweep = 46.0, riser = 47.0, collapse = 47.5
  // end
  static let end = 48.0, wordmark = 48.5, brew = 49.0, brewFrom = 49.08, brewTo = 50.1, url = 50.25, iconSweep = 51.0
  static let finishTime = 52.5
}

enum Film {
  static let length = At.finishTime

  /// Hard cuts. Motion blur never reaches across one.
  static let cuts: [Double] = [0, At.isWord, At.not, At.aLaptop, At.drop, At.linux, At.windows, At.silicon, At.inside]
    + Array(At.names.dropFirst()) + [At.custom, At.command, At.none, At.close, At.resume, At.goAhead, At.breakIt, At.powerOff,
      At.broke, At.powerOff2, At.goBack, At.boot, At.clone, At.keys[0], At.immersive, At.app, At.palette, At.timeline, At.suspend, At.reads, At.disk, At.writes, At.slower, At.purpose, At.safe,
      At.scratch, At.rust, At.free, At.openSource, At.bento, At.end, 1000]

  /// What is held on screen, each with a slow push-in of 1.00 to 1.03 from its first frame to its
  /// last, so that no picture ever stands still.
  static let holds: [(Double, Double)] = {
    let edges: [Double] = [0, At.isWord, At.not, At.aLaptop, At.drop, At.linux, At.windows, At.silicon, At.inside, At.custom,
                           At.command, At.none, At.close, At.resume, At.goAhead, At.powerOff, At.clone, At.keys[0], At.immersive,
                           At.app, At.palette, At.timeline, At.suspend, At.reads, At.disk, At.writes, At.slower, At.purpose, At.safe, At.scratch, At.rust, At.free,
                           At.openSource, At.bento, At.end, At.finishTime]
    return zip(edges, edges.dropFirst()).map { ($0, $1) }
  }()

  static func shot(_ t: Double) -> (Double, Double) {
    var lo = 0.0, hi = 1000.0
    for c in cuts {
      if c <= t + 1e-9 { lo = c } else { hi = c; break }
    }
    return (lo, hi)
  }

  /// The frame at t. `ft` is the frame's own time: it picks the shot, and drives anything that
  /// steps rather than moves (typing, counting, blinking).
  static func draw(_ t: Double, _ ft: Double) -> Canvas {
    let c = Canvas()
    if let h = holds.last(where: { $0.0 <= ft + 1e-9 }) {
      c.scale(CGFloat(1 + 0.03 * prog(t, h.0, h.1 - h.0)), about: mid)
    }
    switch ft {
    case ..<At.aLaptop: Hook.words(c, t)
    case ..<At.drop: Hook.laptop(c, t, ft)
    case ..<At.inside: Hero.draw(c, t, ft)
    case ..<At.command: Names.draw(c, t, ft)
    case ..<At.close: Detect.draw(c, t, ft)
    case ..<At.goAhead: Lid.draw(c, t, ft)
    case ..<At.keys[0]: Snapshots.draw(c, t, ft)
    case ..<At.app: Immersive.draw(c, t, ft)
    case ..<At.palette: AppShot.draw(c, t, ft)
    case ..<At.timeline: Features.palette(c, t)
    case ..<At.suspend: Features.timeline(c, t)
    case ..<At.reads: Features.suspend(c, t)
    case ..<At.scratch: Speed.draw(c, t, ft)
    case ..<At.bento: Made.draw(c, t, ft)
    case ..<At.end: Bento.draw(c, t, ft)
    default: EndCard.draw(c, t, ft)
    }
    return c
  }
}

// MARK: - helpers

/// A punch in: starts at `from` and springs to 1 from t0.
func pop(_ t: Double, _ t0: Double, from: Double = 1.18, f: Double = 4.6, z: Double = 0.74) -> CGFloat {
  CGFloat(1 + (from - 1) * (1 - spring(t - t0, f: f, z: z)))
}

/// An offset that springs to 0 from `by`.
func rise(_ t: Double, _ t0: Double, _ by: Double, f: Double = 3.6, z: Double = 0.8) -> CGFloat {
  CGFloat(by * (1 - spring(t - t0, f: f, z: z)))
}

/// A fade in. The quick ones are a straight switch, so that whatever arrives on a cut is there
/// on the cut's own frame.
func appear(_ t: Double, _ t0: Double, _ d: Double = 0.07) -> Double { d <= 0.06 ? (t >= t0 - 1e-6 ? 1 : 0) : prog(t, t0, d) }

/// The slow drift that keeps a held picture alive.
func drift(_ t: Double, _ t0: Double, _ per: Double = 0.018) -> CGFloat { CGFloat(1 + per * max(0, t - t0)) }

extension Paint {
  /// The headline gradient, purple to pink to coral, across a sprite.
  static func brand(_ s: TextSprite) -> Paint {
    .linear(CGPoint(x: s.ink.minX, y: -s.capHeight * 0.85), CGPoint(x: s.ink.maxX, y: -s.capHeight * 0.15), Pal.brand)
  }
  static func brand(from a: CGPoint, to b: CGPoint) -> Paint { .linear(a, b, Pal.brand) }
}

extension Canvas {
  /// The anchor that puts the middle of a sprite's ink (not of its capitals) on `p`.
  func inkAnchor(_ s: TextSprite, _ p: CGPoint) -> CGPoint { CGPoint(x: p.x, y: p.y - s.capHeight / 2 - s.ink.midY) }

  /// A word centred at p (x: middle of the ink, y: middle of the capitals), scaled about p.
  func word(_ s: TextSprite, at p: CGPoint, _ paint: Paint, scale k: CGFloat = 1, alpha a: Double = 1, align: Align = .center) {
    if a <= 0.001 { return }
    group {
      alpha(a)
      scale(k, about: p)
      text(s, at: p, align: align, paint)
    }
  }
  func word(_ s: TextSprite, at p: CGPoint, _ color: RGBA, scale k: CGFloat = 1, alpha a: Double = 1, align: Align = .center) {
    word(s, at: p, .solid(color), scale: k, alpha: a, align: align)
  }

  /// A headline whose words rise in one after another. The paint spans the whole line.
  func reveal(_ s: String, _ spec: FontSpec, at p: CGPoint, _ t: Double, from t0: Double, stagger: Double = 0.09,
              rise by: Double = 46, _ paint: Paint) {
    let whole = Type.sprite(s, spec)
    let glyphs = Type.letters(s, spec)
    var words: [Int] = []
    var w = 0, afterSpace = false
    for ch in s {
      if ch == " " { afterSpace = true; continue }
      if afterSpace { w += 1; afterSpace = false }
      words.append(w)
    }
    let o = spriteOrigin(whole, p, .center)
    for (i, g) in glyphs.enumerated() {
      let t1 = t0 + stagger * Double(i < words.count ? words[i] : w)
      let a = appear(t, t1, 0.12)
      if a <= 0.001 { continue }
      group {
        alpha(a)
        mask(g.tex, g.rect.offsetBy(dx: o.x, dy: o.y + rise(t, t1, by, f: 3.2, z: 0.82)), paint, local: g.rect)
      }
    }
  }

  /// The ≠ from the app icon: two bars and a leaning slash with round ends. `width` is the bars'
  /// overall width; the pieces can be offset (in icon units) while they assemble.
  func notEqual(_ c: CGPoint, width: CGFloat, _ paint: Paint, top: CGSize = .zero, bottom: CGSize = .zero,
                slash: CGFloat = 1, slashTurn: Double = 0, soft: CGFloat = 0) {
    group {
      translate(c.x, c.y)
      scale(width / 270)
      let a = (CGPoint(x: -111.5 + top.width, y: -40 + top.height), CGPoint(x: 111.5 + top.width, y: -40 + top.height))
      let b = (CGPoint(x: -111.5 + bottom.width, y: 39.75 + bottom.height), CGPoint(x: 111.5 + bottom.width, y: 39.75 + bottom.height))
      let (s0, s1) = (CGPoint(x: 52, y: -98.5), CGPoint(x: -53, y: 98.5))
      let ca = cos(slashTurn * .pi / 180), sa = sin(slashTurn * .pi / 180)
      func turned(_ q: CGPoint) -> CGPoint { CGPoint(x: (q.x * ca - q.y * sa) * slash, y: (q.x * sa + q.y * ca) * slash) }
      // before the slash arrives it hides inside the top bar
      capsules3([a, b, slash > 0.02 ? (turned(s0), turned(s1)) : a], 23.5, paint, soft: soft)
    }
  }
}
