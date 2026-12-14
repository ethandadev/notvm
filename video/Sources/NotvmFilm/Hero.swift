import AppKit

// 4.0 - 8.0: the laptop turns on a black stage. "It just thinks it is." Linux, then Windows 11.

enum Hero {
  /// One continuous path for the laptop from the moment it rises (2.25 s) to the end of the shot.
  static func pose(_ t: Double) -> Pose {
    var p = Hook.front
    p.cy += 760 * (1 - spring(t - (At.shrink - 0.04), f: 2.2, z: 0.88))
    p.lid = -90 + (90 + 7) * spring(t - At.open, f: 1.9, z: 0.8)
    if t < At.lights { return p }
    let turn = E.sineInOut(prog(t, At.lights + 0.3, 4.4))
    let orbit = Pose(lid: 9 + 3 * turn, pitch: -8 + 2 * turn, yaw: -30 + 54 * turn, zoom: 0.91 + 0.06 * turn, cx: 960, cy: 838 + 4 * turn)
    let s = spring(t - At.lights, f: 1.5, z: 0.96)
    var q = Pose.blend(p, orbit, s)
    q.lid = mix(p.lid, orbit.lid, s)
    return q
  }

  /// A soft pool of light on the floor, so the laptop stands on something.
  static func floorLight(_ c: Canvas, _ p: Pose, _ a: Double) {
    let y = p.cy + 70
    c.group {
      c.alpha(a)
      c.scale(1, 0.2, about: CGPoint(x: 960, y: y))
      c.circle(CGPoint(x: 960, y: y), 940, .radial(CGPoint(x: 960, y: y), 0, 940, [.rgb(58, 56, 74, 1), .rgb(34, 33, 44, 0.55), .rgb(20, 20, 26, 0)], [0, 0.45, 1, 1]))
    }
  }

  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = .black
    let p = pose(t)
    // the laptop takes each beat of the headline with a small push toward the viewer
    var punch: CGFloat = 1
    for (at, by) in [(At.drop, 0.06), (At.linux, 0.022), (At.windows, 0.022), (At.silicon, 0.028)] where t >= at {
      punch += CGFloat(by * (1 - spring(t - at, f: 3.4, z: 0.9)))
    }
    let before = c.m
    c.scale(punch, about: CGPoint(x: 960, y: 700))
    floorLight(c, p, 1)

    var state = MacState(pose: p)
    state.reflection = 0.26
    state.glare = 0.1
    let wipe = E.cubicInOut(prog(t, At.windows - 0.05, 0.34))
    state.screen = { s in
      let W = CGFloat(Mac.screenW), H = CGFloat(Mac.screenH)
      let full = CGRect(x: 0, y: 0, width: W, height: H)
      if wipe < 1 { s.image(Art.linux.tex, full) }
      if wipe > 0 {
        let lean: CGFloat = 180
        let x = mixf(-lean, W + lean, wipe)
        let pts = [CGPoint(x: -4, y: 0), CGPoint(x: x + lean, y: 0), CGPoint(x: x - lean, y: H), CGPoint(x: -4, y: H)]
        s.quad(pts, uv: pts.map { CGPoint(x: $0.x / W, y: $0.y / H) }, .texture(Art.windows.tex))
        if wipe < 1 {
          s.group {
            s.additive = true
            let band = [CGPoint(x: x + lean - 110, y: 0), CGPoint(x: x + lean + 8, y: 0), CGPoint(x: x - lean + 8, y: H), CGPoint(x: x - lean - 110, y: H)]
            s.quad(band, uv: [.zero, .zero, .zero, .zero], .solid(.white), alphas: [0, 0.75, 0.75, 0])
          }
        }
      }
    }
    let sw = prog(t, At.drop + 0.02, 1.1)
    c.group {
      if sw > 0 && sw < 1 {
        c.sweep = Sweep(pos: mixf(-100, 2300, E.sineInOut(sw)), width: 120, strength: 0.34 * sin(.pi * sw), angle: 0.35)
      }
      c.laptop(state)
    }
    c.m = before

    // one line at a time, above
    let at = CGPoint(x: 960, y: 158)
    if t < At.linux {
      c.reveal("It just thinks it is.", Type.spec(134), at: at, t, from: At.drop - 0.06,
               .brand(T("It just thinks it is.", 134)))
    } else if t < At.windows {
      c.word(T("Linux.", 168), at: at, .white, scale: pop(t, At.linux, from: 1.2), alpha: appear(t, At.linux, 0.04))
    } else if t < At.silicon {
      c.word(T("Windows 11.", 168), at: at, .white, scale: pop(t, At.windows, from: 1.2), alpha: appear(t, At.windows, 0.04))
    } else {
      let s = T("On Apple silicon.", 150)
      c.word(s, at: at, .brand(s), scale: pop(t, At.silicon, from: 1.18) * drift(t, At.silicon, 0.02), alpha: appear(t, At.silicon, 0.04))
    }
  }
}
