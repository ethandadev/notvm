import SwiftUI

// 04 / SNAPSHOT (22.5 to 28.5 s). A timeline runs across the purple. The coral playhead drops a
// keyframe on each beat and a snapshot of the machine rises out of it. The fourth one goes wrong:
// it turns coral, jitters and shatters. The playhead whips back to the second keyframe, the
// pieces fly back together, the snapshot drops into the timeline and folds into a grid of disk
// blocks; the grid clones itself, again and again, until copies tile the frame. Then every
// block falls and piles up into columns.

enum Snap {
  static let start = 22.5
  static let keys: [Double] = [23.0, 23.5, 24.0]
  static let fail = 24.5
  static let rewind = 25.0
  static let rewindDur = 0.3
  static let restore = 25.5
  static let fold = 26.0
  static let stages: [(Double, Int)] = [(26.5, 2), (27.0, 4), (27.25, 8), (27.5, 16), (27.625, 32)]
  static let fall = 28.0

  static let pxPlay: Double = 520, pxScroll: Double = 360

  /// Smooth start for a constant speed run.
  static func run(_ u: Double) -> Double { u <= 0 ? 0 : u - 0.2 * (1 - exp(-u / 0.2)) }

  /// Playhead position along the timeline (world px) before the rewind.
  static func playW(_ t: Double) -> Double { 700 + pxPlay * run(t - start) }
  static func scrollFwd(_ t: Double) -> Double { pxScroll * run(t - start) }

  static var keyW: [Double] { keys.map { playW($0) } }
  static let parkX: Double = 900

  /// How far the timeline has scrolled left (px).
  static func scroll(_ t: Double) -> Double {
    if t < rewind { return scrollFwd(t) }
    let target = keyW[1] - parkX
    let p = E.quartInOut(prog(t, rewind, rewindDur))
    let s = mix(scrollFwd(rewind), target, p)
    return s + (t > rewind + rewindDur ? 30 * (t - rewind - rewindDur) : 0)
  }

  static func play(_ t: Double) -> Double {
    if t < rewind { return playW(t) }
    return mix(playW(rewind), keyW[1], E.quartInOut(prog(t, rewind, rewindDur)))
  }

  /// The playhead's frame x (also where SUSPEND leaves it).
  static func playheadX(_ t: Double) -> CGFloat { CGFloat(play(t) - scroll(t)) }

  /// Tick marks along the timeline.
  static func ticks(_ ctx: GraphicsContext, t: Double, y: CGFloat, color: Color, grow: (CGFloat) -> Double) {
    let s = CGFloat(t < start ? 0 : scroll(t))
    let step: CGFloat = 40
    let first = Int(((s - 40) / step).rounded(.down))
    var minor = Path(), major = Path()
    for i in first...(first + Int(2000 / step) + 2) {
      let x = CGFloat(i) * step - s
      let g = CGFloat(grow(x))
      if g <= 0.001 { continue }
      let big = i % 4 == 0
      let h = (big ? 28 : 12) * g
      let r = CGRect(x: x - (big ? 1.5 : 1), y: y - 14 - h, width: big ? 3 : 2, height: h)
      if big { major.addRect(r) } else { minor.addRect(r) }
    }
    ctx.fill(major, color.opacity(0.9))
    ctx.fill(minor, color.opacity(0.5))
  }

  static func playhead(_ ctx: GraphicsContext, x: CGFloat, y: CGFloat, height: CGFloat, color: Color) {
    guard height > 1 else { return }
    ctx.fill(Path(CGRect(x: x - 2, y: y - height * 0.8, width: 4, height: height)), color)
    var tri = Path()
    let top = y - height * 0.8
    tri.move(to: CGPoint(x: x - 14, y: top - 18))
    tri.addLine(to: CGPoint(x: x + 14, y: top - 18))
    tri.addLine(to: CGPoint(x: x, y: top + 2))
    tri.closeSubpath()
    ctx.fill(tri, color)
  }

  // grid of disk blocks
  static let block: CGFloat = 44, gap: CGFloat = 10
  static var gridSize: CGFloat { 4 * block + 3 * gap }
  static let spacing: CGFloat = 300
  static let g0 = CGPoint(x: 900, y: 400)

  /// Lattice cell of grid i (8 columns by 4 rows), in the order they are born.
  static let cells: [(Int, Int)] = {
    var c: [(Int, Int)] = [(0, 0), (1, 0), (0, 1), (1, 1), (2, 0), (3, 0), (2, 1), (3, 1)]
    for r in 2...3 { for col in 0...3 { c.append((col, r)) } }
    for r in 0...3 { for col in 4...7 { c.append((col, r)) } }
    return c
  }()

  static func gridCenter(_ i: Int) -> CGPoint {
    let (c, r) = cells[i]
    return CGPoint(x: g0.x + CGFloat(c) * spacing, y: g0.y + CGFloat(r) * spacing)
  }

  static func blockCenter(_ i: Int, _ r: Int, _ c: Int) -> CGPoint {
    let g = gridCenter(i)
    let o = -gridSize / 2 + block / 2
    return CGPoint(x: g.x + o + CGFloat(c) * (block + gap), y: g.y + o + CGFloat(r) * (block + gap))
  }

  static func gridCount(_ t: Double) -> Int {
    var n = 1
    for s in stages where t >= s.0 { n = s.1 }
    return n
  }

  /// Where the clone camera looks: zoom steps out as the copies multiply.
  static func gridView(_ t: Double) -> (CGPoint, CGFloat) {
    let center = CGPoint(x: g0.x + 3.5 * spacing, y: g0.y + 1.5 * spacing)
    let zs: [(Double, Double)] = [(26.95, 0.86), (27.2, 0.78), (27.45, 0.72), (27.6, 0.68)]
    var z = 1.0
    for (tt, v) in zs { z = mix(z, v, E.cubicInOut(prog(t, tt, 0.22))) }
    let pan = E.cubicInOut(prog(t, 26.9, 0.8))
    let c = lerpPt(CGPoint(x: 960, y: 540), center, pan)
    return (c, CGFloat(z))
  }

  static func field(_ t: Double) -> Field { t >= 28.375 && t < 28.5 ? .paper : .purple }
}

struct Snapshot: View {
  let t: Double

  var body: some View {
    Canvas { ctx, _ in draw(ctx) }
      .frame(width: 1920, height: 1080)
  }

  func cam() -> Cam {
    var c = baseCam(t)
    c.rot += 1.0 * sin(2 * .pi * 0.3 * (t - Snap.start))
    // the failure shakes the roll
    if t >= Snap.fail && t < Snap.rewind {
      c.rot += 3 * sin(2 * .pi * 11 * (t - Snap.fail)) * (1 - prog(t, Snap.fail, 0.5))
    }
    // whip with the rewind
    let wp = prog(t, Snap.rewind, Snap.rewindDur)
    if wp > 0 && wp < 1 { c.rot -= 2.5 * sin(.pi * wp) }
    return c
  }

  func draw(_ ctx0: GraphicsContext) {
    var ctx = ctx0
    ctx.field(Snap.field(t), breathe: 0.5 + 0.5 * sin(2 * .pi * t))
    var w = ctx
    w.camera(cam())
    let drop = E.expoIn(prog(t, 26.55, 0.4))
    if drop < 1 { timeline(w, drop: drop) }
    if t < Snap.fold + 0.2 { thumbs(w) }
    if t >= Snap.fold { grids(ctx0, cam: cam()) }
    // paper flash on the last eighth
    if t >= 28.375 { ctx0.fill(Path(CGRect(x: 0, y: 0, width: 1920, height: 1080)), K.paper.opacity(1 - 0.6 * prog(t, 28.375, 0.12))) }
  }

  // MARK: the timeline

  func timeline(_ ctx: GraphicsContext, drop: Double) {
    var c = ctx
    c.translateBy(x: 0, y: CGFloat(500 * drop))
    let y = Sus.lineY
    c.fill(Path(CGRect(x: -100, y: y - 2, width: 2120, height: 4)), K.paper.opacity(0.85))
    Snap.ticks(c, t: t, y: y, color: K.paper, grow: { _ in 1 })
    let s = Snap.scroll(t)
    // keyframes
    for (k, tk) in Snap.keys.enumerated() where t >= tk {
      let x = CGFloat(Snap.keyW[k] - s)
      let pop = E.backOut(prog(t, tk, 0.22), 3)
      var sz = 22 * CGFloat(pop)
      if k == 1 { sz *= CGFloat(1 + 0.25 * hit(t, Snap.restore, attack: 0.02, decay: 8)) }
      c.fill(diamond(CGPoint(x: x, y: y), sz), K.paper)
      if k == 1 && t >= Snap.restore {
        let rp = prog(t, Snap.restore, 0.5)
        var ring = c
        ring.opacity = 1 - rp
        ring.stroke(circle(CGPoint(x: x, y: y), 20 + 90 * CGFloat(E.expoOut(rp))), K.paper, 3)
      }
    }
    // the failed keyframe: a coral one that cracks
    if t >= Snap.fail && t < Snap.rewind + 0.2 {
      let x = CGFloat(Snap.playW(Snap.fail) - s)
      let pop = E.backOut(prog(t, Snap.fail, 0.2), 3)
      c.fill(diamond(CGPoint(x: x, y: y), 22 * CGFloat(pop)), K.coral)
    }
    let ph = E.backOut(prog(t, 22.0, 0.25))
    Snap.playhead(c, x: Snap.playheadX(t), y: y, height: CGFloat(200 * ph), color: K.coral)
  }

  // MARK: the snapshots

  func thumbRect(_ k: Int) -> (CGPoint, CGFloat) {
    let s = Snap.scroll(t)
    let x = CGFloat(Snap.keyW[k] - s)
    let tk = Snap.keys[k]
    let rise = spring(t - tk, f: 2.6, z: 0.62)
    var y = CGFloat(mix(Double(Sus.lineY), 400, rise))
    // earlier ones drift back as the next arrives
    var scale = CGFloat(rise) * 1.35
    var later = 0
    for k2 in (k + 1)..<3 where t >= Snap.keys[k2] { later += 1 }
    scale *= CGFloat(1 - 0.16 * Double(later))
    y -= CGFloat(30 * later)
    return (CGPoint(x: x, y: y), scale)
  }

  func thumbs(_ ctx: GraphicsContext) {
    // after the rewind only the second one is shown (restored), until it folds into blocks
    for k in [0, 1, 2].reversed() where t >= Snap.keys[k] {
      if t >= Snap.rewind && k != 1 {
        // the others fade back into the timeline as it rewinds
        let gone = E.expoIn(prog(t, Snap.rewind, 0.25))
        if gone >= 1 { continue }
        let (c, s) = thumbRect(k)
        thumb(ctx, k: k, at: CGPoint(x: c.x, y: c.y + CGFloat(300 * gone)), scale: s * CGFloat(1 - gone), alpha: 1)
        continue
      }
      var (c, s) = thumbRect(k)
      if k == 1 && t >= Snap.restore {
        // restored: back to full size; then drop into the timeline at 26.0
        let r = spring(t - Snap.restore, f: 2.4, z: 0.6)
        s = CGFloat(mix(Double(s), 1.45, r))
        c.y = CGFloat(mix(Double(c.y), 400, r))
        if t >= Snap.fold { return }
      }
      if k == 1 && t >= Snap.rewind && t < Snap.restore + 0.25 {
        // it reassembles from the failed snapshot's pieces
        if t < Snap.restore + 0.25 { shards(ctx, reverse: true); if t < Snap.restore + 0.2 { continue } }
      }
      thumb(ctx, k: k, at: c, scale: s, alpha: 1)
      // capture: brackets snap in and a two-frame flash
      let tk = Snap.keys[k]
      if t >= tk && t < tk + 0.3 { brackets(ctx, at: c, scale: s, p: prog(t, tk, 0.16)) }
      if t >= tk && t < tk + 2 / 60.0 {
        var f = ctx
        f.opacity = 0.9
        f.fill(Path(roundedRect: CGRect(x: c.x - 150 * s, y: c.y - 95 * s, width: 300 * s, height: 190 * s), cornerRadius: 16 * s), K.paper)
      }
    }
    // the failure
    if t >= Snap.fail && t < Snap.rewind { failed(ctx) }
    if t >= Snap.fail + 0.25 && t < Snap.rewind + 0.05 { shards(ctx, reverse: false) }
  }

  func brackets(_ ctx: GraphicsContext, at c: CGPoint, scale s: CGFloat, p: Double) {
    let out = CGFloat(40 * (1 - E.expoOut(p)))
    let w = 150 * s + 18 + out, h = 95 * s + 18 + out
    let arm: CGFloat = 26
    var path = Path()
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
      let x = c.x + CGFloat(sx) * w, y = c.y + CGFloat(sy) * h
      path.move(to: CGPoint(x: x - CGFloat(sx) * arm, y: y))
      path.addLine(to: CGPoint(x: x, y: y))
      path.addLine(to: CGPoint(x: x, y: y - CGFloat(sy) * arm))
    }
    var b = ctx
    b.opacity = 1 - prog(t, Snap.keys.first { t >= $0 && t < $0 + 0.3 } ?? t, 0.3) * 0.0
    b.stroke(path, K.paper, 4)
  }

  /// A snapshot card: a little picture of the machine at that moment.
  func thumb(_ ctx: GraphicsContext, k: Int, at c: CGPoint, scale s: CGFloat, alpha: Double, tint: Color? = nil) {
    guard s > 0.01 else { return }
    var g = ctx
    g.translateBy(x: c.x, y: c.y)
    g.scaleBy(x: s, y: s)
    g.rotate(by: .degrees(Double(k - 1) * 2.5))
    let r = CGRect(x: -150, y: -95, width: 300, height: 190)
    var sh = g
    sh.addFilter(.shadow(color: .black.opacity(0.3), radius: 18, x: 0, y: 12))
    sh.fill(Path(roundedRect: r, cornerRadius: 16), K.paper)
    let inner = r.insetBy(dx: 7, dy: 7)
    var ic = g
    ic.clip(to: Path(roundedRect: inner, cornerRadius: 10))
    if let tint {
      ic.fill(Path(inner), tint)
      return
    }
    switch k {
    case 0:
      ic.fill(Path(inner), K.ink)
      let lines: [CGFloat] = [120, 180, 90, 150, 60]
      for (i, lw) in lines.enumerated() {
        let y = inner.minY + 22 + CGFloat(i) * 26
        ic.fill(Path(roundedRect: CGRect(x: inner.minX + 18, y: y, width: 10, height: 10), cornerRadius: 2), K.coral)
        ic.fill(Path(roundedRect: CGRect(x: inner.minX + 36, y: y, width: lw, height: 10), cornerRadius: 5), K.paper.opacity(0.7))
      }
    case 1:
      if let img = Desk.windows { ic.draw(Image(decorative: img, scale: 2), in: inner) }
    default:
      if let img = Desk.linux { ic.draw(Image(decorative: img, scale: 2), in: inner) }
    }
  }

  /// The fourth snapshot: coral, jittering, labelled, about to break.
  func failed(_ ctx: GraphicsContext) {
    let s = Snap.scroll(t)
    let x = CGFloat(Snap.playW(Snap.fail) - s)
    let rise = spring(t - Snap.fail, f: 2.8, z: 0.6)
    let y = CGFloat(mix(Double(Sus.lineY), 400, rise))
    if t >= Snap.fail + 0.25 { return }
    let tick = Int(t * 30)
    let jx = CGFloat(hash01(tick, 1, 7) - 0.5) * 18, jy = CGFloat(hash01(tick, 2, 7) - 0.5) * 12
    thumb(ctx, k: 3, at: CGPoint(x: x + jx, y: y + jy), scale: CGFloat(rise) * 1.35, alpha: 1, tint: K.coral)
    var l = ctx
    l.translateBy(x: x + jx, y: y + jy)
    l.scaleBy(x: CGFloat(rise) * 1.35, y: CGFloat(rise) * 1.35)
    l.word(Words.get("UPDATE FAILED", .mono(700), tracking: 0.12), size: 24, at: CGPoint(x: 0, y: 8), anchor: .center, color: K.paper)
  }

  /// The failed card's pieces: they scatter on the failure, and (reversed) fly together into the
  /// restored snapshot.
  func shards(_ ctx: GraphicsContext, reverse: Bool) {
    let s = Snap.scroll(t)
    let from = CGPoint(x: CGFloat(Snap.playW(Snap.fail) - s), y: 400)
    let to = thumbRect(1).0
    let n = (8, 5)
    let cw: CGFloat = 405 / CGFloat(n.0), ch: CGFloat = 256 / CGFloat(n.1)
    // scatter amount: 0 = whole, 1 = fully scattered
    var u: Double
    var origin: CGPoint
    if !reverse {
      u = E.expoOut(prog(t, Snap.fail + 0.25, 0.5))
      origin = from
    } else {
      u = 1 - E.expoIn(prog(t, Snap.restore - 0.25, 0.45))
      origin = to
    }
    for i in 0..<n.0 {
      for j in 0..<n.1 {
        let h1 = hash01(i, j, 31), h2 = hash01(i, j, 32), h3 = hash01(i, j, 33)
        let lx = -202 + (CGFloat(i) + 0.5) * cw, ly = -128 + (CGFloat(j) + 0.5) * ch
        let dir = CGPoint(x: lx / 202 + CGFloat(h1 - 0.5), y: ly / 128 + CGFloat(h2 - 0.5) - 0.6)
        let dist = CGFloat(260 + 420 * h3)
        let p = CGPoint(x: origin.x + lx + dir.x * dist * CGFloat(u), y: origin.y + ly + dir.y * dist * CGFloat(u) + CGFloat(500 * u * u))
        let rot = (h1 - 0.5) * 540 * u
        let col = reverse ? mixColor(.coral, .paper, 1 - u) : K.coral
        var b = ctx
        b.translateBy(x: p.x, y: p.y)
        b.rotate(by: .degrees(rot))
        b.opacity = 1 - 0.3 * u
        b.fill(Path(roundedRect: CGRect(x: -cw / 2 + 1.5, y: -ch / 2 + 1.5, width: cw - 3, height: ch - 3), cornerRadius: 4), col)
      }
    }
  }

  // MARK: the grids

  func grids(_ ctx0: GraphicsContext, cam: Cam) {
    var ctx = ctx0
    ctx.camera(cam)
    let (center, z) = Snap.gridView(t)
    ctx.translateBy(x: 960, y: 540)
    ctx.scaleBy(x: z, y: z)
    ctx.translateBy(x: -center.x, y: -center.y)
    let n = Snap.gridCount(t)
    let maxN = min(32, n * 2)
    // the restored snapshot folds into the first grid
    let fold = E.cubicInOut(prog(t, Snap.fold, 0.32))
    let thumbC = CGPoint(x: Snap.g0.x, y: 400)
    var paths: [Int: Path] = [:]
    var ghost: [Int: Path] = [:]
    func add(_ colour: Int, _ p: CGPoint, _ size: CGFloat, ghostOnly: Bool = false, sy: CGFloat = 1, aspect: CGFloat = 1) {
      let r = CGRect(x: p.x - size / 2, y: p.y - size * sy * aspect / 2, width: size, height: size * sy * aspect)
      if ghostOnly { ghost[colour, default: Path()].addRoundedRect(in: r, cornerSize: CGSize(width: 6, height: 6)) }
      else { paths[colour, default: Path()].addRoundedRect(in: r, cornerSize: CGSize(width: 6, height: 6)) }
    }
    // the stage each grid is born in
    func birth(_ i: Int) -> Double? {
      if i == 0 { return nil }
      for s in Snap.stages where i < s.1 { return s.0 }
      return nil
    }
    func parent(_ i: Int) -> Int {
      var prev = 1
      for s in Snap.stages { if i < s.1 { return i - prev }; prev = s.1 }
      return 0
    }
    for i in 0..<maxN {
      let colour = i == 0 ? 0 : 1 + (i % 3)
      for r in 0..<4 {
        for c in 0..<4 {
          var p = Snap.blockCenter(i, r, c)
          var size = Snap.block
          var sy: CGFloat = 1
          var aspect: CGFloat = 1
          if i == 0 && fold < 1 {
            // from the card's cells to the grid
            let cw: CGFloat = 435 / 4, ch: CGFloat = 275 / 4
            let cell = CGPoint(x: thumbC.x - 217 + (CGFloat(c) + 0.5) * cw, y: thumbC.y - 137 + (CGFloat(r) + 0.5) * ch)
            p = lerpPt(cell, p, fold)
            size = CGFloat(mix(Double(cw - 4), Double(Snap.block), fold))
            aspect = CGFloat(mix(Double((ch - 4) / (cw - 4)), 1, fold))
          }
          if let b = birth(i) {
            let start = b + 0.03 * Double(c)
            if t < start { continue }
            let pp = Snap.blockCenter(parent(i), r, c)
            let u = prog(t, start, 0.28)
            if u < 1 {
              let e = E.cubicInOut(u)
              let ctrl = CGPoint(x: (pp.x + p.x) / 2 + (abs(pp.x - p.x) < 1 ? 150 : 0), y: min(pp.y, p.y) - 140)
              let q = bez2(pp, ctrl, p, e)
              for g in 1...3 {
                let eg = E.cubicInOut(max(0, u - 0.07 * Double(g)))
                add(colour, bez2(pp, ctrl, p, eg), size * CGFloat(1 - 0.12 * Double(g)), ghostOnly: true)
              }
              p = q
            }
          }
          // the fall into columns
          if t >= Snap.fall {
            let (lp, landSy) = fallen(i, r, c, from: p, z: z, center: center)
            p = lp
            sy = landSy
          }
          add(colour, p, size, sy: sy, aspect: aspect)
        }
      }
    }
    let cols: [Color] = [K.paper, K.blue, K.pink, K.paper.opacity(0.92)]
    for (k, p) in ghost { var g = ctx; g.opacity = 0.28; g.fill(p, cols[k]) }
    for (k, p) in paths { ctx.fill(p, cols[k]) }
  }

  /// A block falling under gravity onto the floor and stacking in its column.
  func fallen(_ i: Int, _ r: Int, _ c: Int, from p: CGPoint, z: CGFloat, center: CGPoint) -> (CGPoint, CGFloat) {
    let (cellC, cellR) = Snap.cells[i]
    // stack index: blocks in the same column below this one land first
    let stackIndex = (3 - cellR) * 4 + (3 - r)
    let floorWorld = center.y + (1010 - 540) / z
    let pitch = Snap.block + 4
    let restY = floorWorld - Snap.block / 2 - CGFloat(stackIndex) * pitch
    let t0 = Snap.fall + 0.02 * Double(stackIndex % 4) + 0.12 * hash01(i * 16 + r * 4 + c, cellC, 5)
    if t < t0 { return (p, 1) }
    let u = t - t0
    let g = 7000.0 / Double(z)
    var y = Double(p.y) + 0.5 * g * u * u
    var sy: CGFloat = 1
    if y >= Double(restY) {
      let tLand = sqrt(2 * (Double(restY) - Double(p.y)) / g)
      y = Double(restY)
      let since = u - tLand
      sy = CGFloat(1 - 0.35 * exp(-14 * since) * cos(2 * .pi * 6 * since))
    }
    return (CGPoint(x: p.x, y: CGFloat(y)), sy)
  }

  static func fieldAt(_ t: Double, _ p: CGPoint) -> Field { Snap.field(t) }
}
