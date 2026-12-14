import AppKit

// 0.0 - 4.0: "This" "is" "not" (which becomes the ≠), "a laptop.", and the word becomes one.

let mid = CGPoint(x: 960, y: 540)

enum Hook {
  static func words(_ c: Canvas, _ t: Double) {
    if t < At.isWord {
      c.background = .black
      c.word(T("This", 430), at: mid, .white, scale: pop(t, At.this, from: 1.32) * drift(t, At.this, 0.05), alpha: appear(t, At.this, 0.035))
    } else if t < At.not {
      c.background = .white
      c.word(T("is", 430), at: mid, .black, scale: pop(t, At.isWord, from: 1.26) * drift(t, At.isWord, 0.05))
    } else {
      c.background = .black
      not(c, t)
    }
  }

  static func not(_ c: Canvas, _ t: Double) {
    let size: CGFloat = 500
    let spec = Type.spec(size)
    let whole = T("not", size)
    let letters = Type.letters("not", spec)
    let y = c.inkAnchor(whole, mid).y
    let grow = pop(t, At.not, from: 1.34) * drift(t, At.not, 0.06)
    let m = E.cubicInOut(prog(t, At.strike, 0.15))
    let o = c.spriteOrigin(whole, CGPoint(x: mid.x, y: y), .center)
    c.group {
      c.scale(grow, about: mid)
      for g in letters {
        // each letter falls toward the middle as the mark takes over
        let gc = CGPoint(x: o.x + g.ink.midX, y: o.y + g.ink.midY)
        let a = 1 - prog(t, At.strike + 0.02, 0.09)
        if a <= 0.001 { continue }
        c.group {
          c.alpha(a)
          c.translate(mixf(0, mid.x - gc.x, m), mixf(0, mid.y - gc.y, m))
          c.scale(mixf(1, 0.2, m), about: gc)
          c.mask(g.tex, g.rect.offsetBy(dx: o.x, dy: o.y), .brand(from: CGPoint(x: whole.ink.minX, y: -250), to: CGPoint(x: whole.ink.maxX, y: -100)), local: g.rect)
        }
      }
    }
    if t >= At.strike {
      let s = spring(t - At.strike, f: 4.6, z: 0.72)
      let slash = spring(t - At.strike - 0.045, f: 5, z: 0.6)
      c.group {
        c.alpha(appear(t, At.strike, 0.05))
        c.scale(drift(t, At.strike, 0.1), about: mid)
        c.notEqual(mid, width: 540, .linear(CGPoint(x: -135, y: -90), CGPoint(x: 135, y: 90), Pal.brand),
                   top: CGSize(width: -520 * (1 - s), height: 0), bottom: CGSize(width: 520 * (1 - s), height: 0),
                   slash: CGFloat(slash), slashTurn: -70 * (1 - slash))
      }
    }
  }

  /// The pose that puts the screen's centre on the frame's centre, seen from the front.
  nonisolated(unsafe) static var front: Pose = {
    var p = Pose(lid: 7, pitch: -5, yaw: 0, zoom: 1.24, cx: 960, cy: 0)
    p.cy = 540 - Rig(p).screenPoint(Mac.screenW / 2, Mac.screenH / 2).y
    return p
  }()

  static func laptop(_ c: Canvas, _ t: Double, _ ft: Double) {
    let dark = E.cubicInOut(prog(t, At.lights, 0.55))
    c.background = .mix(.white, .black, dark)

    let text = T("a laptop.", 390)
    let shrunk = spring(t - At.shrink, f: 3.0, z: 0.86)
    let k = pop(t, At.aLaptop, from: 1.24) * CGFloat(mix(1, 0.54, shrunk)) * drift(t, At.aLaptop, 0.012)
    let wordAt = CGPoint(x: 960, y: 540 + 14 * shrunk)
    let gone = E.cubicInOut(prog(t, At.wake + 0.3, 0.24))

    // the word in ink, on the white; the laptop covers it and the screen repaints it in white
    if gone < 1 { c.word(text, at: wordAt, RGBA.mix(Pal.ink, .white, dark), scale: k, alpha: 1 - gone) }

    guard t >= At.shrink - 0.03 else { return }
    let pose = Hero.pose(t)
    if dark > 0 { Hero.floorLight(c, pose, dark) }
    let on = E.cubicOut(prog(t, At.wake, 0.28))
    var state = MacState(pose: pose)
    state.shadow = 1 - dark
    state.reflection = 0.26 * dark
    state.glare = 0.09
    state.screen = { s in
      let W = CGFloat(Mac.screenW), H = CGFloat(Mac.screenH)
      if on > 0 {
        s.group {
          s.alpha(on)
          s.scale(mixf(1.08, 1, on), about: CGPoint(x: W / 2, y: H / 2))
          s.image(Art.linux.tex, CGRect(x: 0, y: 0, width: W, height: H))
        }
        let bloom = hit(t, At.wake, attack: 0.04, decay: 9)
        if bloom > 0.005 { s.fill(CGRect(x: 0, y: 0, width: W, height: H), .white.alpha(0.3 * bloom)) }
      }
    }
    c.laptop(state)

    // the word again, inside the screen
    let rig = Rig(pose)
    if gone < 1 && rig.lidFront.facing(rig.cam, w: Mac.L, h: Mac.H) {
      let q = rig.screen.corners(rig.cam, w: Mac.screenW, h: Mac.screenH)
      c.group {
        c.clipQuad = q.map { SIMD2(Float($0.x), Float($0.y)) }
        if on > 0 {
          c.layer(blur: 16, opacity: 0.45 * on * (1 - gone)) { c.word(text, at: CGPoint(x: wordAt.x, y: wordAt.y + 8), .black, scale: k) }
        }
        c.word(text, at: wordAt, .white, scale: k, alpha: 1 - gone)
      }
    }
  }
}
