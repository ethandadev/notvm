import AppKit
import VisionKit

// What the machine's process, which is written in Rust, calls. It loads this library when a picture is first frozen
// and not before (crates/notvm-display/src/live.rs). All of it is called on the main thread.

/// Told to the machine's process: the picture is to go, or (with its address) a link was clicked.
typealias Tell = @convention(c) (_ context: UnsafeMutableRawPointer?, _ what: Int32, _ text: UnsafePointer<CChar>?) -> Void
enum Told { static let done: Int32 = 1, link: Int32 = 2 }

/// Freeze a picture over `view`: `pixels` as 0x00RRGGBB words, which are copied, shown at this place in the view, in
/// points from its top left. `held` says that the shortcut's key is down. Nil if this Mac cannot read pictures.
@MainActor @_cdecl("notvm_live_begin")
public func begin(_ view: UnsafeMutableRawPointer, _ pixels: UnsafePointer<UInt32>, _ width: Int, _ height: Int,
                  _ x: Double, _ y: Double, _ shownWidth: Double, _ shownHeight: Double, _ held: Bool,
                  _ context: UnsafeMutableRawPointer?,
                  _ tell: @escaping @convention(c) (UnsafeMutableRawPointer?, Int32, UnsafePointer<CChar>?) -> Void)
    -> UnsafeMutableRawPointer? {
    guard ImageAnalyzer.isSupported, let picture = Picture.make(pixels, width, height) else { return nil }
    let under = Unmanaged<NSView>.fromOpaque(view).takeUnretainedValue()
    let frozen = FrozenView(over: under, picture: picture,
                            at: CGRect(x: x, y: y, width: shownWidth, height: shownHeight), held: held) { what, text in
        if let text { text.withCString { tell(context, what, $0) } } else { tell(context, what, nil) }
    }
    frozen.begin()
    return Unmanaged.passRetained(frozen).toOpaque()
}

/// The picture is now shown at another place in the view, which changed size.
@MainActor @_cdecl("notvm_live_place")
public func place(_ frozen: UnsafeMutableRawPointer, _ x: Double, _ y: Double, _ width: Double, _ height: Double) {
    Unmanaged<FrozenView>.fromOpaque(frozen).takeUnretainedValue()
        .place(CGRect(x: x, y: y, width: width, height: height))
}

/// Take the keyboard again, which the view underneath was given.
@MainActor @_cdecl("notvm_live_focus")
public func focus(_ frozen: UnsafeMutableRawPointer) {
    Unmanaged<FrozenView>.fromOpaque(frozen).takeUnretainedValue().takeKeyboard()
}

/// Let the picture go and forget it. `frozen` is not to be used again.
@MainActor @_cdecl("notvm_live_end")
public func end(_ frozen: UnsafeMutableRawPointer) {
    Unmanaged<FrozenView>.fromOpaque(frozen).takeRetainedValue().end()
}

/// The frozen picture, in memory only. It is wiped when the last that reads it lets go.
enum Picture {
    static func make(_ pixels: UnsafePointer<UInt32>, _ width: Int, _ height: Int) -> CGImage? {
        let bytes = width * height * 4
        guard bytes > 0, let copy = malloc(bytes) else { return nil }
        memcpy(copy, pixels, bytes)
        guard let source = CGDataProvider(dataInfo: nil, data: copy, size: bytes, releaseData: { _, data, size in
            memset_s(UnsafeMutableRawPointer(mutating: data), size, 0, size)
            free(UnsafeMutableRawPointer(mutating: data))
        }) else {
            free(copy)
            return nil
        }
        let layout = CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.noneSkipFirst.rawValue
        return CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
                       space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGBitmapInfo(rawValue: layout),
                       provider: source, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
    }
}
