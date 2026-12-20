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
}
