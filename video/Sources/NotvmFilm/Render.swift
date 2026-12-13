import SwiftUI
import Accelerate
import ImageIO
import UniformTypeIdentifiers

// The frame pipeline: draw the film at 2x with ImageRenderer straight into our own bitmap,
// Lanczos it down to 1920x1080, add a little dither and grain, and hand the BGRA bytes on.

let fps = 60.0
let outW = 1920, outH = 1080
let ss = Int(ProcessInfo.processInfo.environment["SS"] ?? "2") ?? 2

@MainActor final class FrameRenderer {
  let bigW = outW * ss, bigH = outH * ss
  let big: UnsafeMutableRawPointer
  let small: UnsafeMutableRawPointer
  let acc: UnsafeMutablePointer<Float>
  let ctx: CGContext
  var scaleTemp: UnsafeMutableRawPointer?
  let space = CGColorSpace(name: CGColorSpace.sRGB)!

  init() {
    big = UnsafeMutableRawPointer.allocate(byteCount: bigW * bigH * 4, alignment: 64)
    small = UnsafeMutableRawPointer.allocate(byteCount: outW * outH * 4, alignment: 64)
    acc = UnsafeMutablePointer<Float>.allocate(capacity: outW * outH * 4)
    ctx = CGContext(data: big, width: bigW, height: bigH, bitsPerComponent: 8, bytesPerRow: bigW * 4, space: space,
                    bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    ctx.interpolationQuality = .high
    ctx.setShouldAntialias(true)
    ctx.setAllowsFontSmoothing(false)
    ctx.setShouldSmoothFonts(false)
  }

  /// Draws one picture of the film at time t into `small` (BGRA, 8-bit, before dither).
  private func draw(_ t: Double) {
    gT = t
    memset(big, 0, bigW * bigH * 4)
    let k = CGFloat(ss)
    if Film.projected(t) || ProcessInfo.processInfo.environment["RENDERPATH"] == "scale" {
      // Views with projectionEffect (the laptop) only keep their perspective right when the
      // whole view is scaled up and rasterized at 1x.
      let view = Film(t: t).frame(width: Frame.w, height: Frame.h)
        .scaleEffect(k, anchor: .topLeading)
        .frame(width: CGFloat(bigW), height: CGFloat(bigH), alignment: .topLeading)
        .environment(\.colorScheme, .light)
      let renderer = ImageRenderer(content: view)
      renderer.proposedSize = ProposedViewSize(width: CGFloat(bigW), height: CGFloat(bigH))
      renderer.isOpaque = true
      renderer.render(rasterizationScale: 1) { _, paint in paint(ctx) }
    } else {
      let view = Film(t: t).frame(width: Frame.w, height: Frame.h)
        .environment(\.colorScheme, .light)
      let renderer = ImageRenderer(content: view)
      renderer.proposedSize = ProposedViewSize(width: Frame.w, height: Frame.h)
      renderer.isOpaque = true
      renderer.render(rasterizationScale: k) { _, paint in
        ctx.saveGState()
        ctx.scaleBy(x: k, y: k)
        paint(ctx)
        ctx.restoreGState()
      }
    }
    var src = vImage_Buffer(data: big, height: vImagePixelCount(bigH), width: vImagePixelCount(bigW), rowBytes: bigW * 4)
    var dst = vImage_Buffer(data: small, height: vImagePixelCount(outH), width: vImagePixelCount(outW), rowBytes: outW * 4)
    if scaleTemp == nil {
      let n = vImageScale_ARGB8888(&src, &dst, nil, vImage_Flags(kvImageHighQualityResampling | kvImageGetTempBufferSize))
      scaleTemp = UnsafeMutableRawPointer.allocate(byteCount: max(1, n), alignment: 64)
    }
    vImageScale_ARGB8888(&src, &dst, scaleTemp, vImage_Flags(kvImageHighQualityResampling))
  }

  /// Renders frame `index` (with subframes when something moves fast) and returns BGRA bytes.
  func frame(_ index: Int) -> UnsafeMutableRawPointer {
    let t = Double(index) / fps
    let n = Shutter.subframes(t)
    if n <= 1 {
      draw(t)
    } else {
      // 180 degree shutter: subframes spread over half a frame, centred on t, but kept inside
      // t's own shot, so a cut never blends the shots either side of it.
      let count = outW * outH * 4
      acc.update(repeating: 0, count: count)
      let (lo, hi) = Shutter.shot(t)
      let a = max(t - 0.25 / fps, lo), b = min(t + 0.25 / fps, hi - 1e-7)
      for k in 0..<n {
        let st = a + (Double(k) + 0.5) / Double(n) * (b - a)
        draw(st)
        vDSP.add(acc: acc, bytes: small.assumingMemoryBound(to: UInt8.self), count: count)
      }
      let p = small.assumingMemoryBound(to: UInt8.self)
      let inv = 1 / Float(n)
      parallelRows(outH) { y in
        let a = self.acc + y * outW * 4, q = p + y * outW * 4
        for i in 0..<(outW * 4) { q[i] = UInt8(clamping: Int((a[i] * inv).rounded())) }
      }
    }
    grain(index)
    return small
  }

  /// Blue-noise grain (a fresh offset of one tile every frame, about 0.7% of full scale) and
  /// ±1 LSB TPDF dither per channel, so flat fields and soft lifts never band.
  private func grain(_ index: Int) {
    let p = small.assumingMemoryBound(to: UInt8.self)
    let seed = UInt64(index &+ 1) &* 0x9E3779B97F4A7C15
    let tile = BlueNoise.tile, n = BlueNoise.n
    let ox = Int(hash01(index, 1) * Double(n)), oy = Int(hash01(index, 2) * Double(n))
    let amp = Float(ProcessInfo.processInfo.environment["GRAIN"].flatMap(Double.init) ?? 1.8)
    parallelRows(outH) { y in
      var rng = PCG(seed: seed ^ (UInt64(y) &* 0xD1B54A32D192ED03))
      let row = p + y * outW * 4
      let trow = ((y + oy) % n) * n
      for x in 0..<outW {
        let g = tile[trow + (x + ox) % n] * amp
        for c in 0..<3 {
          let d = (rng.unit() + rng.unit() - 1)
          let v = Float(row[x * 4 + c]) + g + d
          row[x * 4 + c] = UInt8(clamping: Int((v + 0.5).rounded(.down)))
        }
        row[x * 4 + 3] = 255
      }
    }
  }

  func png(_ index: Int, to url: URL) {
    let bytes = frame(index)
    let c = CGContext(data: bytes, width: outW, height: outH, bitsPerComponent: 8, bytesPerRow: outW * 4, space: space,
                      bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    let img = c.makeImage()!
    let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)!
    CGImageDestinationAddImage(dest, img, nil)
    CGImageDestinationFinalize(dest)
  }
}

extension vDSP {
  static func add(acc: UnsafeMutablePointer<Float>, bytes: UnsafePointer<UInt8>, count: Int) {
    parallelRows(outH) { y in
      let o = y * outW * 4
      for i in o..<(o + outW * 4) { acc[i] += Float(bytes[i]) }
    }
  }
}

/// Streams frames into ffmpeg.
final class Encoder {
  let process = Process()
  let pipe = Pipe()

  init(out: String) throws {
    process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
    process.arguments = ["ffmpeg", "-y", "-hide_banner", "-loglevel", "error",
      "-f", "rawvideo", "-pix_fmt", "bgra", "-s", "\(outW)x\(outH)", "-r", "60", "-i", "-",
      "-vf", "scale=out_color_matrix=bt709:out_range=tv:flags=accurate_rnd+full_chroma_int,format=yuv420p",
      "-c:v", "libx264", "-profile:v", "high", "-preset", "slow", "-crf", "14", "-pix_fmt", "yuv420p",
      "-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709", "-color_range", "tv",
      "-movflags", "+faststart", out]
    process.standardInput = pipe
    try process.run()
  }

  func write(_ p: UnsafeRawPointer, count: Int) {
    pipe.fileHandleForWriting.write(Data(bytesNoCopy: UnsafeMutableRawPointer(mutating: p), count: count, deallocator: .none))
  }

  func finish() {
    try? pipe.fileHandleForWriting.close()
    process.waitUntilExit()
  }
}

/// A tile of blue noise: white noise with its low frequencies taken out, unit variance.
enum BlueNoise {
  static let n = 256
  static let tile: [Float] = {
    var rng = PCG(seed: 0xB10E)
    var w = [Float](repeating: 0, count: n * n)
    for i in 0..<(n * n) { w[i] = rng.unit() - 0.5 }
    // blur (three box passes, wrapping) and subtract: a high-pass
    var b = w
    for _ in 0..<3 {
      var tmp = b
      for y in 0..<n { for x in 0..<n {
        var s: Float = 0
        for d in -2...2 { s += b[y * n + (x + d + n) % n] }
        tmp[y * n + x] = s / 5
      } }
      for y in 0..<n { for x in 0..<n {
        var s: Float = 0
        for d in -2...2 { s += tmp[((y + d + n) % n) * n + x] }
        b[y * n + x] = s / 5
      } }
    }
    var h = [Float](repeating: 0, count: n * n)
    var v: Float = 0
    for i in 0..<(n * n) { h[i] = w[i] - b[i]; v += h[i] * h[i] }
    let sd = sqrt(v / Float(n * n))
    return h.map { $0 / sd }
  }()
}
