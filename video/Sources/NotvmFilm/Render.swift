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
    // paper underneath everything
    memset(big, 245, bigW * bigH * 4)
    let k = CGFloat(ss)
    let view = Film(t: t).frame(width: Frame.w, height: Frame.h)
      .scaleEffect(k, anchor: .topLeading)
      .frame(width: Frame.w * k, height: Frame.h * k, alignment: .topLeading)
      .environment(\.colorScheme, .light)
    let renderer = ImageRenderer(content: view)
    renderer.proposedSize = ProposedViewSize(width: Frame.w * k, height: Frame.h * k)
    renderer.isOpaque = true
    renderer.render(rasterizationScale: 1) { _, paint in
      ctx.saveGState()
      paint(ctx)
      ctx.restoreGState()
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
      // 180 degree shutter: subframes spread over half a frame, centred on t.
      let count = outW * outH * 4
      acc.update(repeating: 0, count: count)
      for k in 0..<n {
        let st = t + (Double(k) + 0.5 - Double(n) / 2) / Double(n) * (0.5 / fps)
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

  /// ±1.5/255 TPDF dither per channel and 0.5% monochrome grain, new every frame.
  private func grain(_ index: Int) {
    let p = small.assumingMemoryBound(to: UInt8.self)
    let seed = UInt64(index &+ 1) &* 0x9E3779B97F4A7C15
    parallelRows(outH) { y in
      var rng = PCG(seed: seed ^ (UInt64(y) &* 0xD1B54A32D192ED03))
      let row = p + y * outW * 4
      for x in 0..<outW {
        let g = (rng.unit() - 0.5) * 2 * 0.005 * 255
        for c in 0..<3 {
          let n = (rng.unit() + rng.unit() - 1) * 1.5 + g
          let v = Float(row[x * 4 + c]) + n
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
