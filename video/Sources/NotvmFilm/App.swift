import AppKit

// 25.5 - 28.5: the app itself. Its own window, large, turning in space while a light crosses it.

enum AppShot {
  // the window as captured, cut just above the next row of machines
  static let W: Double = 1560, H: Double = 1060

  static func draw(_ c: Canvas, _ t: Double, _ ft: Double) {
    c.background = Pal.paper
    let u = prog(t, At.app, At.palette - At.app)
    let turn = E.sineOut(u)
    let arrive = spring(t - At.app, f: 2.4, z: 0.86)

    let yaw = -23 + 19 * turn + 6 * (1 - arrive)
    let pitch = 7 - 5.5 * turn
    let s = (0.715 + 0.027 * turn) * mix(0.9, 1, arrive)
    let centre = V3(960, mix(800, 690, arrive), 0)
    let ux = rotX(rotY(V3(1, 0, 0), yaw), pitch) * s
    let vy = rotX(rotY(V3(0, 1, 0), yaw), pitch) * s
    let face = Face(o: centre - ux * (W / 2) - vy * (H / 2), u: ux, v: vy)
    let cam = Camera(d: 2500, ox: 960, oy: 620)

    c.group {
      c.concat(face.matrix(cam))
      let r = CGRect(x: 0, y: 0, width: W, height: H)
      c.rect(r.offsetBy(dx: 0, dy: 62), radius: 52, n: 2.4, .solid(.rgb(30, 16, 70, 0.34)), soft: 58)
      let sw = prog(t, At.app + 0.7, 1.25)
      c.group {
        if sw > 0 && sw < 1 {
          c.sweep = Sweep(pos: mixf(300, 1800, E.sineInOut(sw)), width: 96, strength: 0.34 * pow(sin(.pi * sw), 0.6), angle: 0.42)
        }
        c.image(Art.overview.tex, r, radius: 52, n: 2, crop: CGRect(x: 0, y: 0, width: 1, height: H / 2000))
      }
      c.rect(r, radius: 52, .solid(.black.alpha(0.3)), ring: 2.5)
    }

    c.word(T("A real Mac app.", 150), at: CGPoint(x: 960, y: 104 - rise(t, At.app, 40)), Pal.ink, scale: pop(t, At.app, from: 1.16, f: 5))
    c.word(T("Pin your machines. Watch their load.", 52, .semibold), at: CGPoint(x: 960, y: 218 + rise(t, At.app + 0.05, 24)), Pal.muted,
           alpha: appear(t, At.app + 0.1, 0.12))
  }
}
