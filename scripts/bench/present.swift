// How long a picture takes from being handed over to being on the screen, in full screen: the window's way (a Core
// Animation layer whose contents is an IOSurface, as in crates/notvm-display/src/layer.rs) and a CAMetalLayer that
// draws the same IOSurface into a drawable of its own (ROADMAP: "Metal renderer for the VM window").
//
//   swiftc -O scripts/bench/present.swift -o /tmp/present && /tmp/present layer|metal [width height] [seconds]
//
// It covers the main screen for the seconds given, takes no clicks and no keyboard, and needs the Screen Recording
// permission it already has (it asks for none). What it captures is only a corner of its own window. Each picture
// carries its number as black and white squares; the time it was on the screen is ScreenCaptureKit's. Capturing may
// keep macOS from putting a full-screen window straight on the display, so `metal --no-capture` also says the times
// Metal itself gives, without it.
import AppKit
import Metal
import QuartzCore
import ScreenCaptureKit

let arguments = CommandLine.arguments.filter { !$0.hasPrefix("--") }
let capture = !CommandLine.arguments.contains("--no-capture")
guard arguments.count > 1, ["layer", "metal"].contains(arguments[1]) else {
    print("usage: present layer|metal [width height] [seconds] [--no-capture]")
    exit(2)
}
let metal = arguments[1] == "metal"
let size = arguments.count > 3 ? (Int(arguments[2])!, Int(arguments[3])!) : (1920, 1200)
let seconds = arguments.count > 4 ? Double(arguments[4])! : 5
let bits = 16
let square = 40

func now() -> Double { CACurrentMediaTime() }

func surface() -> IOSurface {
    IOSurface(properties: [.width: size.0, .height: size.1, .bytesPerElement: 4, .pixelFormat: 0x42475241 as UInt32])!
}

/// The number as squares along the top left corner, the rest a shade that changes, so that the whole picture is new.
func draw(_ number: Int, into surface: IOSurface) {
    surface.lock(options: [], seed: nil)
    let stride = surface.bytesPerRow / 4
    let base = surface.baseAddress.assumingMemoryBound(to: UInt32.self)
    for y in 0..<square {
        for bit in 0..<bits {
            let colour: UInt32 = number >> bit & 1 == 1 ? 0xffff_ffff : 0xff00_0000
            (base + y * stride + bit * square).update(repeating: colour, count: square)
        }
    }
    surface.unlock(options: [], seed: nil)
}

final class Run: NSObject, SCStreamOutput, NSApplicationDelegate {
    var window: NSWindow!
    let layer: CALayer = metal ? CAMetalLayer() : CALayer()
    var surfaces = [surface(), surface(), surface()]
    var device: MTLDevice!
    var queue: MTLCommandQueue!
    var pipeline: MTLRenderPipelineState!
    var textures: [MTLTexture] = []
    var stream: SCStream?
    var number = 0
    let lock = NSLock()
    var handed: [Int: Double] = [:]
    var seen: [Int: Double] = [:]
    var presented: [Int: Double] = [:]
    var cost: [Double] = []
    var gpu: [Double] = []
    var link: CADisplayLink!
    var began = 0.0

    func applicationDidFinishLaunching(_ notification: Notification) {
        let screen = NSScreen.main!
        window = NSWindow(contentRect: screen.frame, styleMask: .borderless, backing: .buffered, defer: false)
        window.level = .screenSaver
        window.ignoresMouseEvents = true
        window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        let view = NSView(frame: screen.frame)
        layer.frame = view.bounds
        layer.isOpaque = true
        layer.contentsGravity = .resize
        layer.backgroundColor = .black
        if let metalLayer = layer as? CAMetalLayer {
            device = MTLCreateSystemDefaultDevice()!
            queue = device.makeCommandQueue()!
            metalLayer.device = device
            metalLayer.pixelFormat = .bgra8Unorm
            metalLayer.drawableSize = CGSize(
                width: screen.frame.width * screen.backingScaleFactor,
                height: screen.frame.height * screen.backingScaleFactor)
            let library = try! device.makeLibrary(source: """
                #include <metal_stdlib>
                using namespace metal;
                struct Out { float4 at [[position]]; float2 uv; };
                vertex Out corner(uint id [[vertex_id]]) {
                    float2 uv = float2((id << 1) & 2, id & 2);
                    return { float4(uv * float2(2, -2) + float2(-1, 1), 0, 1), uv };
                }
                fragment float4 sample(Out in [[stage_in]], texture2d<float> t [[texture(0)]]) {
                    constexpr sampler s(filter::linear);
                    return float4(t.sample(s, in.uv).rgb, 1);
                }
                """, options: nil)
            let description = MTLRenderPipelineDescriptor()
            description.vertexFunction = library.makeFunction(name: "corner")
            description.fragmentFunction = library.makeFunction(name: "sample")
            description.colorAttachments[0].pixelFormat = .bgra8Unorm
            pipeline = try! device.makeRenderPipelineState(descriptor: description)
            let texture = MTLTextureDescriptor.texture2DDescriptor(
                pixelFormat: .bgra8Unorm, width: size.0, height: size.1, mipmapped: false)
            textures = surfaces.map { device.makeTexture(descriptor: texture, iosurface: $0, plane: 0)! }
        }
        view.layer = layer
        view.wantsLayer = true
        window.contentView = view
        window.orderFrontRegardless()
        Task { @MainActor in
            if capture { try await self.record(screen) }
            // A moment for the window to appear.
            try await Task.sleep(nanoseconds: 1_000_000_000)
            self.began = now()
            self.link = screen.displayLink(target: self, selector: #selector(self.tick))
            self.link.add(to: .main, forMode: .common)
        }
    }

    /// Only the squares, at one pixel a point of the screen's own.
    func record(_ screen: NSScreen) async throws {
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        let id = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as! CGDirectDisplayID
        let display = content.displays.first { $0.displayID == id }!
        let configuration = SCStreamConfiguration()
        let scale = screen.backingScaleFactor
        // The squares are the picture's, which fills the screen.
        let wide = Double(bits * square) * screen.frame.width / Double(size.0)
        let high = Double(square) * screen.frame.height / Double(size.1)
        configuration.sourceRect = CGRect(x: 0, y: 0, width: wide, height: high)
        configuration.width = Int(wide * scale)
        configuration.height = Int(high * scale)
        configuration.minimumFrameInterval = CMTime(value: 1, timescale: 240)
        configuration.pixelFormat = 0x42475241
        configuration.queueDepth = 8
        configuration.showsCursor = false
        let filter = SCContentFilter(display: display, excludingWindows: [])
        stream = SCStream(filter: filter, configuration: configuration, delegate: nil)
        try stream!.addStreamOutput(self, type: .screen, sampleHandlerQueue: DispatchQueue(label: "capture"))
        try await stream!.startCapture()
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard let attachments = CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false)
                as? [[SCStreamFrameInfo: Any]],
              let time = attachments.first?[.displayTime] as? UInt64,
              let pixels = buffer.imageBuffer else { return }
        CVPixelBufferLockBaseAddress(pixels, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(pixels, .readOnly) }
        let width = CVPixelBufferGetWidth(pixels)
        let row = CVPixelBufferGetHeight(pixels) / 2 * CVPixelBufferGetBytesPerRow(pixels)
        let base = CVPixelBufferGetBaseAddress(pixels)!.advanced(by: row).assumingMemoryBound(to: UInt8.self)
        var read = 0
        for bit in 0..<bits where base[(bit * width / bits + width / bits / 2) * 4 + 1] > 128 { read |= 1 << bit }
        var scale = mach_timebase_info_data_t()
        mach_timebase_info(&scale)
        let at = Double(time) * Double(scale.numer) / Double(scale.denom) / 1e9
        lock.lock()
        if read > 0, seen[read] == nil { seen[read] = at }
        lock.unlock()
    }

    @objc func tick(_ link: CADisplayLink) {
        if now() - began > seconds { return finish() }
        number += 1
        let n = number
        let index = n % surfaces.count
        draw(n, into: surfaces[index])
        let start = now()
        if let metalLayer = layer as? CAMetalLayer {
            guard let drawable = metalLayer.nextDrawable() else { return }
            let pass = MTLRenderPassDescriptor()
            pass.colorAttachments[0].texture = drawable.texture
            pass.colorAttachments[0].loadAction = .dontCare
            pass.colorAttachments[0].storeAction = .store
            let commands = queue.makeCommandBuffer()!
            let encoder = commands.makeRenderCommandEncoder(descriptor: pass)!
            encoder.setRenderPipelineState(pipeline)
            encoder.setFragmentTexture(textures[index], index: 0)
            encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
            encoder.endEncoding()
            drawable.addPresentedHandler { drawable in
                self.lock.lock()
                if drawable.presentedTime > 0 { self.presented[n] = drawable.presentedTime }
                self.lock.unlock()
            }
            commands.addCompletedHandler { buffer in
                self.lock.lock()
                self.gpu.append(buffer.gpuEndTime - buffer.gpuStartTime)
                self.lock.unlock()
            }
            commands.present(drawable)
            commands.commit()
        } else {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            layer.contents = surfaces[index]
            CATransaction.commit()
            CATransaction.flush()
        }
        lock.lock()
        handed[n] = start
        cost.append(now() - start)
        lock.unlock()
    }

    func finish() {
        link.invalidate()
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) {
            self.window.orderOut(nil)
            self.report()
            exit(0)
        }
    }

    func report() {
        lock.lock()
        defer { lock.unlock() }
        func spread(_ values: [Double]) -> String {
            let sorted = values.sorted()
            guard !sorted.isEmpty else { return "none" }
            func at(_ share: Int) -> Double { sorted[(sorted.count - 1) * share / 100] * 1000 }
            return String(format: "p50 %.2f p95 %.2f ms", at(50), at(95))
        }
        func after(_ times: [Int: Double]) -> [Double] { times.compactMap { n, at in handed[n].map { at - $0 } } }
        print("\(arguments[1]) \(size.0)x\(size.1): \(handed.count) handed over in \(seconds) s")
        if capture { print("  on screen (captured): \(seen.count), after \(spread(after(seen)))") }
        if metal { print("  on screen (Metal's word): \(presented.count), after \(spread(after(presented)))") }
        print("  handing over took \(spread(cost))" + (metal ? "; the GPU's copy \(spread(gpu))" : ""))
    }
}

let application = NSApplication.shared
application.setActivationPolicy(.accessory)
let run = Run()
application.delegate = run
application.run()
