import AppKit

// 28.5 - 36.0: three things the app does that are worth knowing at first sight. Each is a headline
// and its proof: the command palette as it is, snapshots along a timeline, and the Mac's own idle
// time and battery as the reason to suspend. (The app's own captures are of the app as it is.)

enum Features {
  static let grey = RGBA.hex(0x6e6e73)

  /// The app's window (a capture, cut to W x H) turning in space for a moment, as in AppShot.
  static func window(_ c: Canvas, _ t: Double, from t0: Double, length: Double, _ pic: Picture, W: Double, H: Double,
                     scale base: Double, yaw yaw0: Double) {
    let u = prog(t, t0, length)
    let turn = E.sineOut(u)
    let arrive = spring(t - t0, f: 2.4, z: 0.86)
    let yaw = yaw0 + 19 * turn * (yaw0 < 0 ? 1 : -1) + 6 * (1 - arrive) * (yaw0 < 0 ? 1 : -1)
    let pitch = 6 - 4.5 * turn
    let s = (base + 0.02 * turn) * mix(0.9, 1, arrive)
    let centre = V3(960, mix(790, 668, arrive), 0)
    let ux = rotX(rotY(V3(1, 0, 0), yaw), pitch) * s
    let vy = rotX(rotY(V3(0, 1, 0), yaw), pitch) * s
    let face = Face(o: centre - ux * (W / 2) - vy * (H / 2), u: ux, v: vy)
    let cam = Camera(d: 2500, ox: 960, oy: 640)
    c.group {
      c.concat(face.matrix(cam))
      let r = CGRect(x: 0, y: 0, width: W, height: H)
      c.rect(r.offsetBy(dx: 0, dy: 62), radius: 52, n: 2.4, .solid(.rgb(30, 16, 70, 0.34)), soft: 58)
      c.image(pic.tex, r, radius: 52, n: 2, crop: CGRect(x: 0, y: 0, width: 1, height: H / Double(pic.size.height)))
      c.rect(r, radius: 52, .solid(.black.alpha(0.3)), ring: 2.5)
    }
  }

  /// A headline and the grey line under it, both rising in on `t0`.
  static func heading(_ c: Canvas, _ t: Double, _ t0: Double, _ head: String, _ sub: String, _ ink: RGBA, _ subInk: RGBA) {
    c.word(T(head, 150), at: CGPoint(x: 960, y: 104 - rise(t, t0, 40)), ink, scale: pop(t, t0, from: 1.16, f: 5))
    c.word(T(sub, 52, .semibold), at: CGPoint(x: 960, y: 196 + rise(t, t0 + 0.05, 24)), subInk, alpha: appear(t, t0 + 0.1, 0.12))
  }

  // MARK: Command palette

  static func palette(_ c: Canvas, _ t: Double) {
    c.background = Pal.paper
    heading(c, t, At.palette, "Press ⌘K.", "Every action, and every machine.", Pal.ink, grey)
    window(c, t, from: At.palette, length: At.timeline - At.palette, Art.palette, W: 1880, H: 1320, scale: 0.6, yaw: 20)
  }

  // MARK: Snapshots on a timeline

  static let snapshotNames = ["fresh-install", "before-postgres-17", "before-upgrade", "today"]

  static func timeline(_ c: Canvas, _ t: Double) {
    c.background = .black
    c.reveal("Snapshots, on a timeline.", Type.spec(120), at: CGPoint(x: 960, y: 190), t, from: At.timeline - 0.08, stagger: 0.07, .solid(.white))
    let y: CGFloat = 700
    let xs: [CGFloat] = [330, 650, 970, 1290].map { $0 + 60 }
    // the line draws itself from the first point to the last
    let line = E.sineInOut(prog(t, At.timeline + 0.1, 1.1))
    c.capsule(CGPoint(x: xs[0] - 150, y: y), CGPoint(x: xs[0] - 150 + (xs[3] - xs[0] + 300) * CGFloat(line), y: y), 4, .solid(.white.alpha(0.28)))
    let w: CGFloat = 270, h: CGFloat = 169
    for (i, name) in snapshotNames.enumerated() {
      let t0 = At.timeline + 0.2 + 0.25 * Double(i)
      let a = appear(t, t0, 0.1)
      if a <= 0.001 { continue }
      let last = i == snapshotNames.count - 1
      let x = xs[i]
      c.group {
        c.alpha(a)
        let k = pop(t, t0, from: 0.86, f: 4.2, z: 0.7)
        c.scale(k, about: CGPoint(x: x, y: y))
        let q = CGRect(x: x - w / 2, y: y - 90 - h, width: w, height: h)
        c.rect(q.offsetBy(dx: 0, dy: 10), radius: 16, .solid(.black.alpha(0.6)), soft: 14)
        c.image(Art.linux.tex, q, radius: 16)
        c.rect(q, radius: 16, .solid(.white.alpha(last ? 0.7 : 0.3)), ring: last ? 3 : 1.5)
        c.capsule(CGPoint(x: x, y: y - 90), CGPoint(x: x, y: y - 22), 2.5, .solid(.white.alpha(0.3)))
        c.circle(CGPoint(x: x, y: y), 17, last ? .brand(from: CGPoint(x: x - 17, y: y - 17), to: CGPoint(x: x + 17, y: y + 17)) : .solid(.white))
        c.word(T(name, 38, .semibold), at: CGPoint(x: x, y: y + 78), last ? .white : Pal.mutedOnDark)
      }
    }
    c.word(T("Go back to any of them.", 60, .semibold), at: CGPoint(x: 960, y: 930 + rise(t, At.timeline + 1.2, 24)), Pal.mutedOnDark,
           alpha: appear(t, At.timeline + 1.2, 0.12))
  }
}
