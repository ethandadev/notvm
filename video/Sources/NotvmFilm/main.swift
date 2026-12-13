import SwiftUI
import AppKit

// notvm film renderer.
//   NotvmFilm --out film.mp4 [--from s] [--to s]
//   NotvmFilm --stills 1.0,2.5,... --stills-dir dir

let filmLength = 70.0

struct Options {
  var from = 0.0
  var to = filmLength
  var out = "out/picture.mp4"
  var stills: [Double] = []
  var stillsDir = "out/stills"
  var probe: [Double] = []
}

func parse() -> Options {
  var o = Options()
  var args = CommandLine.arguments.dropFirst().makeIterator()
  while let a = args.next() {
    switch a {
    case "--from": o.from = Double(args.next() ?? "0") ?? 0
    case "--to": o.to = Double(args.next() ?? "70") ?? 70
    case "--out": o.out = args.next() ?? o.out
    case "--stills": o.stills = (args.next() ?? "").split(separator: ",").compactMap { Double($0.trimmingCharacters(in: .whitespaces)) }
    case "--probe": o.probe = (args.next() ?? "").split(separator: ",").compactMap { Double($0) }
    case "--stills-dir": o.stillsDir = args.next() ?? o.stillsDir
    case "--shutter-report": break
    default: FileHandle.standardError.write("unknown option \(a)\n".data(using: .utf8)!); exit(2)
    }
  }
  return o
}

@MainActor func run() throws {
  _ = NSApplication.shared
  let o = parse()
  if !o.probe.isEmpty { probe(o.probe); return }
  if CommandLine.arguments.contains("--shutter-report") {
    var runs: [(Double, Double)] = []
    var n = 0
    for i in 0..<Int(filmLength * fps) {
      let t = Double(i) / fps
      if Shutter.subframes(t) > 1 {
        n += 1
        if let last = runs.last, abs(last.1 - (t - 1 / fps)) < 1e-6 { runs[runs.count - 1].1 = t } else { runs.append((t, t)) }
      }
    }
    for r in runs { print(String(format: "%.3f - %.3f", r.0, r.1)) }
    print("frames with subframes: \(n)")
    return
  }
  let r = FrameRenderer()
  Assets.prepare()
  if !o.stills.isEmpty {
    try FileManager.default.createDirectory(atPath: o.stillsDir, withIntermediateDirectories: true)
    for s in o.stills {
      let i = Int((s * fps).rounded())
      let name = String(format: "%@/t%06.3f.png", o.stillsDir, s)
      let c = Date()
      r.png(i, to: URL(fileURLWithPath: name))
      print(String(format: "still %.3f  %.0f ms", s, Date().timeIntervalSince(c) * 1000))
    }
    return
  }
  let first = Int((o.from * fps).rounded()), last = Int((o.to * fps).rounded())
  let dir = (o.out as NSString).deletingLastPathComponent
  if !dir.isEmpty { try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true) }
  let enc = try Encoder(out: o.out)
  let began = Date()
  for i in first..<last {
    let bytes = r.frame(i)
    enc.write(bytes, count: outW * outH * 4)
    if (i - first) % 60 == 59 {
      let e = Date().timeIntervalSince(began)
      print(String(format: "frame %d/%d  %.0f ms/frame", i + 1, last, e / Double(i - first + 1) * 1000))
    }
  }
  enc.finish()
  let e = Date().timeIntervalSince(began)
  print(String(format: "done: %d frames in %.1f s, %.0f ms/frame", last - first, e, e / Double(max(1, last - first)) * 1000))
}

setvbuf(stdout, nil, _IOLBF, 0)  // progress shows up in logs as it happens
MainActor.assumeIsolated {
  do { try run() } catch { print("error: \(error)"); exit(1) }
}

/// Prints where the laptop's top and bottom are at the given times (for framing checks).
func probe(_ times: [Double]) {
  for t in times {
    let r = Rig(pose(t))
    var ys: [Double] = []
    for f in [r.lidFront, r.lidBack] { ys += f.corners(r.cam, w: Mac.L, h: Mac.H).map { Double($0.y) } }
    ys += r.edge.corners(r.cam, w: 0.99 * Mac.L, h: Mac.T).map { Double($0.y) }
    var xs: [Double] = []
    for f in [r.lidFront, r.lidBack] { xs += f.corners(r.cam, w: Mac.L, h: Mac.H).map { Double($0.x) } }
    xs += r.edge.corners(r.cam, w: 0.99 * Mac.L, h: Mac.T).map { Double($0.x) }
    print(String(format: "t %6.2f  top %6.1f  bottom %6.1f  left %6.1f  right %6.1f", t, ys.min()!, ys.max()!, xs.min()!, xs.max()!))
  }
}
