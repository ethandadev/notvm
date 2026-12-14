import AppKit

// 4.0 - 8.0: the laptop swings round on a black stage under one hard light. "It just thinks it
// is." Then "Linux." and "Windows 11." each get a camera of their own.

enum Hero {
  /// Where the laptop is. 2.36 - 4.0: it grows into the frame, opens, and turns to the start of
  /// the swing. 4.0 - 6.0: the swing, 56 degrees. After that, one set-up per cut.
  static func pose(_ t: Double) -> Pose {
    if t < At.drop {
      let grow = spring(t - At.shrink, f: 3.0, z: 0.86)
      var p = Hook.front
      // the hinge keeps the screen centred as it grows
      p.zoom = mix(0.62, Hook.front.zoom, grow)
      p.cy = mix(600, Hook.front.cy, grow)
      p.lid = -62 + 69 * spring(t - At.open, f: 2.2, z: 0.82)
      let s = spring(t - At.lights, f: 1.7, z: 0.96)
      return Pose.blend(p, swing(At.drop), s)
    }
    if t < At.linux { return swing(t) }
    let u = E.sineOut(prog(t, At.linux, 0.5))
    if t < At.windows {
      return Pose(lid: 6, pitch: -3, yaw: -22 + 4 * u, zoom: 0.89 + 0.04 * u, cx: 960, cy: 868)
    }
    if t < At.silicon {
      let v = E.sineOut(prog(t, At.windows, 0.5))
      return Pose(lid: 12, pitch: -17, yaw: 27 - 4 * v, zoom: 0.77 + 0.04 * v, cx: 960, cy: 814)
    }
    let w = spring(t - At.silicon, f: 1.4, z: 0.95)
    return Pose(lid: 8, pitch: -8, yaw: 12 - 20 * w, zoom: 0.90 - 0.07 * w, cx: 960, cy: 862)
  }

  private static func swing(_ t: Double) -> Pose {
    // most of the way round in the first second and a half, still moving at the cut
    let turn = 0.65 * E.sineInOut(prog(t, At.drop, At.linux - At.drop)) + 0.35 * E.cubicOut(prog(t, At.drop, At.linux - At.drop))
    return Pose(lid: 9 + 3 * turn, pitch: -10 + 4 * turn, yaw: -32 + 56 * turn, zoom: 0.79 + 0.05 * turn, cx: 960, cy: 848)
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
    for (at, by) in [(At.drop, 0.06), (At.linux, 0.07), (At.windows, 0.07), (At.silicon, 0.03)] where t >= at {
      punch += CGFloat(by * (1 - spring(t - at, f: 3.4, z: 0.9)))
    }
    let before = c.m
    c.scale(punch, about: CGPoint(x: 960, y: 700))
    floorLight(c, p, 1)

    var state = MacState(pose: p)
    state.reflection = 0.26
    state.glare = 0.1
    state.screen = { s in
      let full = CGRect(x: 0, y: 0, width: Mac.screenW, height: Mac.screenH)
      s.image((ft < At.windows ? Art.linux : Art.windows).tex, full)
    }
    c.group {
      // one bright band of light crossing the whole machine while it swings, then one per set-up
      for (from, length, strength) in [(At.drop + 0.3, 1.15, 0.72), (At.linux + 0.02, 0.46, 0.34), (At.windows + 0.02, 0.46, 0.34),
                                       (At.silicon + 0.15, 0.8, 0.5)] {
        let sw = prog(t, from, length)
        if sw > 0 && sw < 1 {
          c.sweep = Sweep(pos: mixf(150, 2250, E.sineInOut(sw)), width: 74, strength: strength * pow(sin(.pi * sw), 0.5), angle: 0.38)
        }
      }
      c.laptop(state)
    }
    c.m = before

    // one line at a time, above, whole on its beat
    if t < At.linux {
      let s = T("It just thinks it is.", 208)
      c.word(s, at: CGPoint(x: 960, y: 176), .brand(s), scale: pop(t, At.drop, from: 1.14, f: 6, z: 0.72))
    } else if t < At.windows {
      c.word(T("Linux.", 208), at: CGPoint(x: 960, y: 176), .white, scale: pop(t, At.linux, from: 1.2, f: 6))
    } else if t < At.silicon {
      c.word(T("Windows 11.", 208), at: CGPoint(x: 960, y: 176), .white, scale: pop(t, At.windows, from: 1.2, f: 6))
    } else {
      let s = T("On Apple silicon.", 190)
      c.word(s, at: CGPoint(x: 960, y: 176), .brand(s), scale: pop(t, At.silicon, from: 1.18, f: 6))
    }
  }
}
