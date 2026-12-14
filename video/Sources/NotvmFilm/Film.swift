import AppKit

// The timeline, and the few helpers every shot uses. Picture and sound read the same times.

/// When things happen, in seconds on the 120 BPM grid (a beat is 0.5 s).
enum At {
  // this is not a laptop
  static let this = 0.0, isWord = 0.5, not = 1.0, strike = 1.25
  static let aLaptop = 1.5, shrink = 2.25, open = 2.42, wake = 3.0, lights = 3.4
  // it just thinks it is
  static let drop = 4.0, linux = 6.0, windows = 6.5, silicon = 7.0
  // inside, it's a ...
  static let inside = 8.0, names = [8.0, 9.0, 9.25, 9.5, 9.75], custom = 10.0, typeFrom = 10.06, typeTo = 10.72
  // systemd-detect-virt
  static let command = 11.0, typed = 11.68, enter = 11.75, none = 12.0, noneNote = 12.25, noneSweep = 13.0
  // close it
  static let close = 14.0, shut = 14.75, slam = 15.0, resume = 16.0, counted = 16.4, still = 16.75, idle = 17.0
  // go ahead, break it
  static let goAhead = 18.0, breakIt = 18.5, snapshot = 19.0, peel = 19.25, goBack = 20.0, restore = 20.45, clone = 21.0, clone3 = 21.25, clone9 = 21.5
  // immersive
  static let keys = [22.5, 22.75, 23.0], press = 23.25, immersive = 23.5, zoomFrom = 23.62, full = 24.0, cmdTab = 24.25
  // speed
  static let reads = 25.0, disk = 26.0, boot = 27.0, writes = 28.0, slower = 29.0, purpose = 29.5, safe = 30.0
  // made
  static let scratch = 31.5, rust = 32.5, free = 33.0, openSource = 33.5, doors = 33.76
  // everything
  static let bento = 34.0, tileStep = 0.125, bentoSweep = 36.0, collapse = 37.5
  // end
  static let end = 38.0, wordmark = 38.75, brew = 39.5, brewFrom = 39.62, brewTo = 40.9, url = 41.0, finishTime = 44.0
}

enum Film {
  static let length = 44.0

  /// Hard cuts. Motion blur never reaches across one.
  static let cuts: [Double] = [0, At.isWord, At.not, At.aLaptop, At.drop, At.linux, At.windows, At.silicon, At.inside, At.custom, At.command,
                               At.none, At.close, At.resume, At.goAhead, At.breakIt, At.snapshot, At.goBack, At.clone, At.keys[0], At.immersive,
                               At.reads, At.disk, At.boot, At.writes, At.slower, At.purpose, At.safe, At.scratch, At.rust,
                               At.free, At.openSource, At.bento, At.end, 1000]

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
    switch ft {
    case ..<At.aLaptop: Hook.words(c, t)
    case ..<At.drop: Hook.laptop(c, t, ft)
    case ..<At.inside: Hero.draw(c, t, ft)
    case ..<At.command: Names.draw(c, t, ft)
    case ..<At.close: Detect.draw(c, t, ft)
    case ..<At.goAhead: Lid.draw(c, t, ft)
    case ..<At.keys[0]: Snapshots.draw(c, t, ft)
    case ..<At.reads: Immersive.draw(c, t, ft)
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
