import AppKit

// notvm film renderer.
//   NotvmFilm --out film.mp4 [--from s] [--to s]
//   NotvmFilm --stills 1.0,2.5,... --stills-dir dir
//   NotvmFilm --cues cues.json
// SS sets the supersampling (2), SUB and SUBMAX the fewest and most motion-blur subframes (12, 64).

struct Options {
  var from = 0.0
  var to = Film.length
  var out = "out/picture.mp4"
  var stills: [Double] = []
  var stillsDir = "out/stills"
}

func parse() -> Options {
  var o = Options()
  var args = CommandLine.arguments.dropFirst().makeIterator()
  while let a = args.next() {
    switch a {
    case "--from": o.from = Double(args.next() ?? "0") ?? 0
    case "--to": o.to = Double(args.next() ?? "") ?? Film.length
    case "--out": o.out = args.next() ?? o.out
    case "--stills": o.stills = (args.next() ?? "").split(separator: ",").compactMap { Double($0.trimmingCharacters(in: .whitespaces)) }
    case "--stills-dir": o.stillsDir = args.next() ?? o.stillsDir
    case "--cues":
      let path = args.next() ?? "cues.json"
      do { try Cues.write(path); print("wrote \(Cues.all().count) cues to \(path)") } catch { print("cues: \(error)") }
      exit(0)
    default: FileHandle.standardError.write("unknown option \(a)\n".data(using: .utf8)!); exit(2)
    }
  }
  return o
}

@MainActor func run() throws {
  _ = NSApplication.shared
  let o = parse()
  Art.prepare()
  let r = Renderer()
  if !o.stills.isEmpty {
    try FileManager.default.createDirectory(atPath: o.stillsDir, withIntermediateDirectories: true)
    for s in o.stills {
      let began = Date()
      r.png(Int((s * fps).rounded()), to: URL(fileURLWithPath: String(format: "%@/t%06.3f.png", o.stillsDir, s)))
      print(String(format: "still %.3f  %.0f ms", s, Date().timeIntervalSince(began) * 1000))
    }
    return
  }
  let first = Int((o.from * fps).rounded()), last = Int((o.to * fps).rounded())
  let dir = (o.out as NSString).deletingLastPathComponent
  if !dir.isEmpty { try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true) }
  let enc = try Encoder(out: o.out)
  let began = Date()
  for i in first..<last {
    autoreleasepool { enc.write(r.frame(i), count: outW * outH * 4) }
    if (i - first) % 120 == 119 {
      print(String(format: "frame %d/%d  %.0f ms/frame", i + 1, last, Date().timeIntervalSince(began) / Double(i - first + 1) * 1000))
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
