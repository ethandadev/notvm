import Foundation
import Metal
import MetalPerformanceShaders
import simd
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

// The frame pipeline: each frame is the scene drawn at several instants across a 180 degree
// shutter, each at twice the size on the GPU, averaged in linear light and dithered down to
// 1920x1080 BGRA. Subframes never cross a cut, and a still frame is drawn only once.

let fps = 60.0
let outW = 1920, outH = 1080

final class Renderer {
  let gpu = GPU.shared
  let ss = supersample
  let samples = max(1, Int(ProcessInfo.processInfo.environment["SUB"] ?? "12") ?? 12)
  let maxSamples = max(1, Int(ProcessInfo.processInfo.environment["SUBMAX"] ?? "64") ?? 64)
  let target: MTLTexture
  let acc: MTLBuffer
  let out: MTLBuffer
  private var spare: [MTLTexture] = []

  init() {
    target = Renderer.surface()
    acc = GPU.shared.device.makeBuffer(length: outW * outH * 16, options: .storageModePrivate)!
    out = GPU.shared.device.makeBuffer(length: outW * outH * 4, options: .storageModeShared)!
  }

  static func surface() -> MTLTexture {
    let d = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: outW * supersample, height: outH * supersample, mipmapped: false)
    d.usage = [.renderTarget, .shaderRead, .shaderWrite]
    d.storageMode = .private
    return GPU.shared.device.makeTexture(descriptor: d)!
  }
  private func borrow() -> MTLTexture { spare.popLast() ?? Renderer.surface() }
  private func giveBack(_ t: MTLTexture) { spare.append(t) }

  // MARK: encoding

  private func encoder(_ cb: MTLCommandBuffer, _ tex: MTLTexture, clear: RGBA?) -> MTLRenderCommandEncoder {
    let d = MTLRenderPassDescriptor()
    let a = d.colorAttachments[0]!
    a.texture = tex
    if let c = clear {
      a.loadAction = .clear
      a.clearColor = MTLClearColor(red: Double(c.r), green: Double(c.g), blue: Double(c.b), alpha: Double(c.a))
    } else {
      a.loadAction = .load
    }
    a.storeAction = .store
    let e = cb.makeRenderCommandEncoder(descriptor: d)!
    var frame = SIMD2<Float>(Float(frameW), Float(frameH))
    e.setVertexBytes(&frame, length: MemoryLayout<SIMD2<Float>>.stride, index: 1)
    e.setFragmentBytes(&frame, length: MemoryLayout<SIMD2<Float>>.stride, index: 1)
    return e
  }

  private func draw(_ e: MTLRenderCommandEncoder, _ d: DrawOp) {
    e.setRenderPipelineState(d.additive ? gpu.additive : gpu.over)
    d.v.withUnsafeBytes { e.setVertexBytes($0.baseAddress!, length: $0.count, index: 0) }
    var u = d.u
    e.setFragmentBytes(&u, length: MemoryLayout<Uni>.stride, index: 0)
    e.setFragmentTexture(d.tex ?? gpu.white, index: 0)
    e.setFragmentTexture(d.mask ?? gpu.white, index: 1)
    e.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: d.v.count)
  }

  private func pass(_ cb: MTLCommandBuffer, _ tex: MTLTexture, _ ops: [Op], clear: RGBA?) {
    var e = encoder(cb, tex, clear: clear)
    for op in ops {
      switch op {
      case .draw(let d):
        draw(e, d)
      case .layer(let inner, let blur, let opacity, let add):
        e.endEncoding()
        let layer = borrow()
        pass(cb, layer, inner, clear: .clear)
        var shown = layer
        var blurred: MTLTexture? = nil
        if blur > 0.05 {
          let b = borrow()
          gpu.blur(blur * Float(ss)).encode(commandBuffer: cb, sourceTexture: layer, destinationTexture: b)
          shown = b; blurred = b
        }
        e = encoder(cb, tex, clear: nil)
        var u = Uni()
        u.mode = SIMD4(3, 0, 0, 1)
        u.params = SIMD4(opacity, 1, 1, 1)
        let w = Float(frameW), h = Float(frameH)
        let pts = [SIMD2<Float>(0, 0), SIMD2(w, 0), SIMD2(w, h), SIMD2(0, h)]
        let v = [0, 1, 2, 0, 2, 3].map { Vtx(pos: pts[$0], local: pts[$0], uv: pts[$0] / SIMD2(w, h), w: 1, alpha: 1) }
        draw(e, DrawOp(v: v, u: u, tex: shown, mask: nil, additive: add))
        giveBack(layer)
        if let b = blurred { giveBack(b) }
      }
    }
    e.endEncoding()
  }

  private static func signature(_ ops: [Op], _ h: inout Hasher) {
    for op in ops {
      switch op {
      case .draw(let d):
        d.v.withUnsafeBytes { h.combine(bytes: $0) }
        var u = d.u
        withUnsafeBytes(of: &u) { h.combine(bytes: $0) }
        if let t = d.tex { h.combine(ObjectIdentifier(t)) }
        if let t = d.mask { h.combine(ObjectIdentifier(t)) }
        h.combine(d.additive)
      case .layer(let inner, let blur, let opacity, let add):
        h.combine(1); h.combine(blur); h.combine(opacity); h.combine(add)
        signature(inner, &h)
        h.combine(2)
      }
    }
  }
  private static func signature(_ c: Canvas) -> Int {
    var h = Hasher()
    signature(c.ops, &h)
    h.combine(c.background.r); h.combine(c.background.g); h.combine(c.background.b)
    return h.finalize()
  }

  /// The furthest any corner moves between two drawings of nearly the same instant, in px.
  private static func travel(_ a: [Op], _ b: [Op]) -> Float {
    if a.count != b.count { return 40 }
    var most: Float = 0
    for (x, y) in zip(a, b) {
      switch (x, y) {
      case (.draw(let p), .draw(let q)):
        // a redrawn outline or mask: something is growing or changing shape
        if p.mask !== q.mask || (p.u.mode.y == 1 && p.tex !== q.tex) { most = max(most, 60) }
        if p.u.params.x < 0.02 && q.u.params.x < 0.02 { continue }
        for (u, v) in zip(p.v, q.v) {
          // corners far off the frame don't count
          if u.pos.x < -200 || u.pos.x > 2120 || u.pos.y < -200 || u.pos.y > 1280 { continue }
          most = max(most, simd_distance(u.pos, v.pos))
        }
      case (.layer(let p, _, _, _), .layer(let q, _, _, _)):
        most = max(most, travel(p, q))
      default:
        most = max(most, 40)
      }
    }
    return most
  }

  // MARK: frames

  /// Renders frame `index` and returns its BGRA bytes (valid until the next call).
  @discardableResult
  func frame(_ index: Int) -> UnsafeMutableRawPointer {
    let ft = Double(index) / fps
    let (lo, hi) = Film.shot(ft)
    let a = max(ft - 0.25 / fps, lo), b = min(ft + 0.25 / fps, hi - 1e-6)
    // look at the two ends of the shutter first: how far anything moves decides how many
    // instants are needed for a smooth blur (and a still frame needs only one)
    let first = Film.draw(a, ft), last = Film.draw(b, ft), middle = Film.draw((a + b) / 2, ft)
    var canvases = [middle]
    let s0 = Renderer.signature(first), s1 = Renderer.signature(last), sm = Renderer.signature(middle)
    if samples > 1 && !(s0 == sm && s1 == sm) {
      let travel = max(Renderer.travel(first.ops, middle.ops), Renderer.travel(middle.ops, last.ops)) * 2
      // a slow push-in moves well under a pixel while the shutter is open: nothing to blur
      if travel >= 0.75 {
        let n = min(maxSamples, max(samples, Int((travel / 2.2).rounded(.up))))
        canvases = (0..<n).map { k in Film.draw(a + (Double(k) + 0.5) / Double(n) * (b - a), ft) }
      }
    }

    let cb = gpu.queue.makeCommandBuffer()!
    let clear = cb.makeBlitCommandEncoder()!
    clear.fill(buffer: acc, range: 0..<acc.length, value: 0)
    clear.endEncoding()
    var size = SIMD2<UInt32>(UInt32(outW), UInt32(outH))
    var k = UInt32(ss)
    let group = MTLSize(width: 16, height: 16, depth: 1)
    for c in canvases {
      pass(cb, target, c.ops, clear: c.background)
      let e = cb.makeComputeCommandEncoder()!
      e.setComputePipelineState(gpu.accumulate)
      e.setTexture(target, index: 0)
      e.setBuffer(acc, offset: 0, index: 0)
      e.setBytes(&size, length: 8, index: 1)
      e.setBytes(&k, length: 4, index: 2)
      e.dispatchThreads(MTLSize(width: outW, height: outH, depth: 1), threadsPerThreadgroup: group)
      e.endEncoding()
    }
    let e = cb.makeComputeCommandEncoder()!
    e.setComputePipelineState(gpu.resolve)
    e.setBuffer(acc, offset: 0, index: 0)
    e.setBuffer(out, offset: 0, index: 1)
    e.setBytes(&size, length: 8, index: 2)
    var inv = 1 / Float(canvases.count)
    e.setBytes(&inv, length: 4, index: 3)
    var seed = UInt32(truncatingIfNeeded: index &* 7919 &+ 17)
    e.setBytes(&seed, length: 4, index: 4)
    e.dispatchThreads(MTLSize(width: outW, height: outH, depth: 1), threadsPerThreadgroup: group)
    e.endEncoding()
    cb.commit()
    cb.waitUntilCompleted()
    if let err = cb.error { FileHandle.standardError.write("GPU: \(err)\n".data(using: .utf8)!) }
    return out.contents()
  }

  func png(_ index: Int, to url: URL) {
    let bytes = frame(index)
    let c = CGContext(data: bytes, width: outW, height: outH, bitsPerComponent: 8, bytesPerRow: outW * 4, space: srgbSpace,
                      bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    let img = c.makeImage()!
    let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)!
    CGImageDestinationAddImage(dest, img, nil)
    CGImageDestinationFinalize(dest)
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
