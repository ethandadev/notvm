import AppKit

// 14.0 - 18.0: close the lid and the machine is suspended; open it and it is back in 0.4 s (an
// idle machine, as the README measures it), with everything still open.

enum Lid {
  static func pose(_ t: Double) -> Pose {
    let open = Pose(lid: 10, pitch: -11, yaw: -17 + 3 * prog(t, At.close, 1), zoom: 0.95 + 0.03 * prog(t, At.close, 1), cx: 960, cy: 846)
    let shutView = Pose(lid: -90, pitch: -26, yaw: -14, zoom: 1.08, cx: 960, cy: 372)
    let back = Pose(lid: 12, pitch: -9, yaw: -8, zoom: 0.66, cx: 960, cy: 912)
    if t < At.shut { return open }
    if t < At.slam {
      var p = open
      p.lid = mix(open.lid, -90, E.quadIn(prog(t, At.shut, At.slam - At.shut)))
      return p
    }
    var p = Pose.blend(open, shutView, spring(t - At.slam, f: 1.3, z: 1))
    p.lid = -90 + 3.5 * exp(-22 * (t - At.slam)) * abs(sin(2 * .pi * 7 * (t - At.slam)))
    if t >= At.resume {
      let s = spring(t - At.resume, f: 4.8, z: 0.95)
      p = Pose.blend(p, back, s)
      p.lid = -90 + 102 * spring(t - At.resume, f: 3.4, z: 0.72)
    }
    return p
  }

  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = .black
    let p = pose(t)
    Hero.floorLight(c, p, 0.9)
    var state = MacState(pose: p)
    state.reflection = 0.22
    state.glare = 0.08
    state.screen = { s in desktop(s, ft) }
    if t >= At.slam && t < At.resume {
      let a = E.sineInOut(prog(t, At.slam + 0.12, 0.3))
      state.sleep = a * (0.55 - 0.45 * cos(2 * .pi * (t - At.slam - 0.42) / 0.8))
    }
    c.laptop(state)

    // Close it.
    if t < At.resume {
      let s = T("Close it.", 176)
      let squash = hit(t, At.slam, attack: 0.02, decay: 11)
      let at = CGPoint(x: 960, y: 170)
      c.group {
        c.scale(1 + 0.05 * squash, 1 - 0.24 * squash, about: CGPoint(x: 960, y: 230))
        c.word(s, at: at, .white, scale: pop(t, At.close, from: 1.2), alpha: appear(t, At.close, 0.04) * (1 - prog(t, At.slam + 0.2, 0.18)))
      }
      c.word(T("Suspended.", 60, .semibold), at: CGPoint(x: 960, y: 936 + rise(t, At.slam + 0.3, 30)), Pal.mutedOnDark,
             alpha: appear(t, At.slam + 0.3, 0.2))
    } else {
      // 0.00 counting up to 0.40 takes exactly 0.4 s
      let value = min(0.4, max(0, ft - At.resume))
      let text = ft < At.counted - 0.001 ? String(format: "%.2f s", value) : "0.4 s"
      let s = T(text, 300, digits: true)
      let land = hit(t, At.counted, attack: 0.02, decay: 10)
      c.word(s, at: CGPoint(x: 960, y: 250), .brand(s), scale: CGFloat(1 + 0.07 * land) * drift(t, At.counted, 0.012),
             alpha: appear(t, At.resume + 0.09, 0.05))
      c.word(T("Everything still open.", 68, .semibold), at: CGPoint(x: 960, y: 462 + rise(t, At.still, 36)), .white,
             alpha: appear(t, At.still, 0.15))
      c.word(T("Resume time of an idle machine, measured on an M3 Max.", 24, .semibold), at: CGPoint(x: 960, y: 1046), Pal.mutedOnDark,
             alpha: appear(t, At.idle, 0.2))
      let flash = hit(t, At.resume, attack: 0.02, decay: 12)
      if flash > 0.01 { c.fill(CGRect(x: 0, y: 0, width: 1920, height: 1080), .white.alpha(0.2 * flash)) }
    }
  }

  /// A desktop with work open on it, drawn in screen pixels.
  static func desktop(_ c: Canvas, _ ft: Double) {
    let W = CGFloat(Mac.screenW), H = CGFloat(Mac.screenH)
    c.image(Art.linux.tex, CGRect(x: 0, y: 0, width: W, height: H))
    window(c, CGRect(x: 130, y: 120, width: 1000, height: 760), dark: true)
    let tints: [UInt32] = [0xc792ea, 0x82aaff, 0xc3e88d, 0xf78c6c, 0x89ddff, 0x8f93a8]
    for row in 0..<13 {
      var x = CGFloat(190 + [0, 44, 88, 88, 44, 0][row % 6])
      let y = 232 + CGFloat(row) * 46
      for k in 0..<3 {
        let w = CGFloat(70 + hash01(row, k, 7) * 210)
        if x + w > 1070 { break }
        c.rect(CGRect(x: x, y: y, width: w, height: 17), radius: 8.5, .solid(.hex(tints[(row * 3 + k * 5) % tints.count], 0.92)))
        x += w + 22
      }
    }
    if ft.truncatingRemainder(dividingBy: 0.5) < 0.28 {
      c.rect(CGRect(x: 190, y: 232 + 13 * 46 - 8, width: 14, height: 34), .solid(.white))
    }
    window(c, CGRect(x: 900, y: 430, width: 900, height: 600), dark: true)
    let mono = Type.spec(42, .regular, mono: true)
    for (i, line) in ["$ ./watch.sh", "watching for changes", "", "$ "].enumerated() where !line.isEmpty {
      let s = Type.sprite(line, mono)
      let o = CGPoint(x: 950, y: 580 + CGFloat(i) * 62)
      c.mask(s.tex, s.rect.offsetBy(dx: o.x, dy: o.y), .solid(i == 1 ? Pal.muted : .hex(0xe6e6ea)), local: s.rect)
    }
  }

  private static func window(_ c: Canvas, _ r: CGRect, dark: Bool) {
    c.rect(r.offsetBy(dx: 0, dy: 22), radius: 26, .solid(.black.alpha(0.4)), soft: 32)
    c.rect(r, radius: 24, .solid(.hex(0x1b1c27)))
    c.rect(CGRect(x: r.minX, y: r.minY, width: r.width, height: 66), radius: 24, .solid(.hex(0x2a2c3c)))
    c.rect(CGRect(x: r.minX, y: r.minY + 42, width: r.width, height: 24), .solid(.hex(0x2a2c3c)))
    for i in 0..<3 { c.circle(CGPoint(x: r.maxX - 40 - CGFloat(i) * 46, y: r.minY + 33), 13, .solid(.hex(0x6f7289))) }
  }
}
