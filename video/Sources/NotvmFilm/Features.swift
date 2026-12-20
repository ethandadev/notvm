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

  // MARK: Suspend when the Mac is idle or low on battery

  private static func toggle(_ c: Canvas, _ p: CGPoint, on k: Double) {
    let r = CGRect(x: p.x - 58, y: p.y - 18, width: 116, height: 68 - 14)
    let off = RGBA.hex(0x48484a), onc = RGBA.hex(0x30d158)
    c.rect(r, radius: 27, .solid(.mix(off, onc, k)))
    c.circle(CGPoint(x: r.minX + 27 + CGFloat(k) * (r.width - 54), y: r.midY), 23, .solid(.white), soft: 1)
  }

  static func suspend(_ c: Canvas, _ t: Double) {
    c.background = .white
    heading(c, t, At.suspend, "It sleeps when you do.", "Off until you turn it on.", Pal.ink, grey)
    let card = CGRect(x: 360, y: 330, width: 1200, height: 560)
    let a = appear(t, At.suspend + 0.1, 0.12)
    c.group {
      c.alpha(a)
      c.translate(0, rise(t, At.suspend + 0.1, 50))
      c.rect(card.offsetBy(dx: 0, dy: 22), radius: 40, n: 2.7, .solid(.rgb(30, 16, 70, 0.22)), soft: 40)
      c.rect(card, radius: 40, n: 2.7, .solid(.hex(0x1c1c1e)))
      c.rect(card, radius: 40, n: 2.7, .solid(.white.alpha(0.12)), ring: 1.6)
      let rows: [(String, String, String, Double)] = [
        ("Suspend when this Mac is idle", "After no keyboard or mouse use for", "30 min", At.suspend + 0.7),
        ("Suspend when the battery is low", "At or below", "20%", At.suspend + 1.2),
      ]
      for (i, row) in rows.enumerated() {
        let y0 = card.minY + 50 + CGFloat(i) * 252
        let k = E.sineInOut(prog(t, row.3, 0.25))
        c.word(T(row.0, 50, .semibold), at: CGPoint(x: card.minX + 60, y: y0 + 30), .white, align: .left)
        toggle(c, CGPoint(x: card.maxX - 120, y: y0 + 30), on: k)
        c.group {
          c.alpha(k)
          c.word(T(row.1, 40, .medium), at: CGPoint(x: card.minX + 60, y: y0 + 120), Pal.mutedOnDark, align: .left)
          c.word(T(row.2, 40, .semibold), at: CGPoint(x: card.maxX - 60, y: y0 + 120), .white, align: .right)
        }
        if i == 0 { c.rect(CGRect(x: card.minX + 60, y: y0 + 190, width: card.width - 120, height: 1.5), .solid(.white.alpha(0.12))) }
      }
    }
    c.word(T("Your Mac’s own idle time and battery level, nothing else.", 44, .semibold), at: CGPoint(x: 960, y: 985 + rise(t, At.suspend + 1.6, 20)),
           grey, alpha: appear(t, At.suspend + 1.6, 0.12))
  }
}
