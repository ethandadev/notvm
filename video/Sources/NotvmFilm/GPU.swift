import Foundation
import Metal
import MetalPerformanceShaders
import CoreGraphics

// The Metal device, the pipelines, and textures made from pictures and from CoreGraphics drawing.

let frameW: CGFloat = 1920, frameH: CGFloat = 1080
let supersample = Int(ProcessInfo.processInfo.environment["SS"] ?? "2") ?? 2
let srgbSpace = CGColorSpace(name: CGColorSpace.sRGB)!

final class GPU: @unchecked Sendable {
  static let shared = GPU()
  let device: MTLDevice
  let queue: MTLCommandQueue
  let over: MTLRenderPipelineState
  let additive: MTLRenderPipelineState
  let accumulate: MTLComputePipelineState
  let resolve: MTLComputePipelineState
  /// A single opaque white texel, bound when a draw needs no texture.
  let white: MTLTexture
  private var blurs: [Int: MPSImageGaussianBlur] = [:]

  init() {
    device = MTLCreateSystemDefaultDevice()!
    queue = device.makeCommandQueue()!
    let lib = try! device.makeLibrary(source: shaderSource, options: nil)
    func pipe(_ add: Bool, _ device: MTLDevice) -> MTLRenderPipelineState {
      let d = MTLRenderPipelineDescriptor()
      d.vertexFunction = lib.makeFunction(name: "vs")
      d.fragmentFunction = lib.makeFunction(name: "fs")
      let c = d.colorAttachments[0]!
      c.pixelFormat = .rgba16Float
      c.isBlendingEnabled = true
      c.sourceRGBBlendFactor = .one
      c.sourceAlphaBlendFactor = .one
      c.destinationRGBBlendFactor = add ? .one : .oneMinusSourceAlpha
      c.destinationAlphaBlendFactor = add ? .one : .oneMinusSourceAlpha
      return try! device.makeRenderPipelineState(descriptor: d)
    }
    over = pipe(false, device)
    additive = pipe(true, device)
    accumulate = try! device.makeComputePipelineState(function: lib.makeFunction(name: "accumulate")!)
    resolve = try! device.makeComputePipelineState(function: lib.makeFunction(name: "resolve")!)
    let wd = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .r8Unorm, width: 1, height: 1, mipmapped: false)
    white = device.makeTexture(descriptor: wd)!
    var one: UInt8 = 255
    white.replace(region: MTLRegionMake2D(0, 0, 1, 1), mipmapLevel: 0, withBytes: &one, bytesPerRow: 1)
  }

  func blur(_ sigma: Float) -> MPSImageGaussianBlur {
    let key = Int((sigma * 4).rounded())
    if let b = blurs[key] { return b }
    let b = MPSImageGaussianBlur(device: device, sigma: max(0.25, Float(key) / 4))
    b.edgeMode = .clamp
    blurs[key] = b
    return b
  }

  private func mipmap(_ t: MTLTexture) {
    let cb = queue.makeCommandBuffer()!
    let blit = cb.makeBlitCommandEncoder()!
    blit.generateMipmaps(for: t)
    blit.endEncoding()
    cb.commit()
    cb.waitUntilCompleted()
  }

  /// A premultiplied BGRA texture of a picture, converted to sRGB, with mipmaps.
  func texture(_ img: CGImage, width: Int? = nil, height: Int? = nil, mipmaps: Bool = true) -> MTLTexture {
    let w = width ?? img.width, h = height ?? img.height
    let bytes = UnsafeMutableRawPointer.allocate(byteCount: w * h * 4, alignment: 64)
    bytes.initializeMemory(as: UInt8.self, repeating: 0, count: w * h * 4)
    defer { bytes.deallocate() }
    let ctx = CGContext(data: bytes, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: srgbSpace,
                        bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    ctx.interpolationQuality = .high
    ctx.draw(img, in: CGRect(x: 0, y: 0, width: w, height: h))
    let d = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .bgra8Unorm, width: w, height: h, mipmapped: mipmaps)
    d.usage = [.shaderRead]
    let t = device.makeTexture(descriptor: d)!
    t.replace(region: MTLRegionMake2D(0, 0, w, h), mipmapLevel: 0, withBytes: bytes, bytesPerRow: w * 4)
    if mipmaps { mipmap(t) }
    return t
  }

  /// An 8-bit coverage mask drawn with CoreGraphics. The context is set up y-up, as CoreGraphics
  /// likes; `draw` paints white where the mask should be opaque.
  func mask(width w: Int, height h: Int, mipmaps: Bool, _ draw: (CGContext) -> Void) -> MTLTexture {
    let w = max(1, w), h = max(1, h)
    let bytes = UnsafeMutableRawPointer.allocate(byteCount: w * h, alignment: 64)
    bytes.initializeMemory(as: UInt8.self, repeating: 0, count: w * h)
    defer { bytes.deallocate() }
    let ctx = CGContext(data: bytes, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w,
                        space: CGColorSpace(name: CGColorSpace.linearGray)!, bitmapInfo: CGImageAlphaInfo.none.rawValue)!
    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)
    ctx.setAllowsFontSmoothing(false)
    ctx.setShouldSmoothFonts(false)
    ctx.setShouldSubpixelPositionFonts(true)
    ctx.setShouldSubpixelQuantizeFonts(false)
    ctx.setFillColor(gray: 1, alpha: 1)
    ctx.setStrokeColor(gray: 1, alpha: 1)
    draw(ctx)
    let d = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .r8Unorm, width: w, height: h, mipmapped: mipmaps && w > 1 && h > 1)
    d.usage = [.shaderRead]
    let t = device.makeTexture(descriptor: d)!
    t.replace(region: MTLRegionMake2D(0, 0, w, h), mipmapLevel: 0, withBytes: bytes, bytesPerRow: w)
    if t.mipmapLevelCount > 1 { mipmap(t) }
    return t
  }
}
