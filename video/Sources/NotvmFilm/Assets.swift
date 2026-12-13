import SwiftUI
import CoreImage
import ImageIO

// Things drawn once per run: the wallpapers, and the two desktops rendered into textures at 2x
// the screen's size (3880x2458), so they stay sharp all the way through the push.

@MainActor enum Assets {
  static var linux: CGImage!
  static var linuxWarm: CGImage!
  static var windows: CGImage!

  static func prepare() {
    // the project's own screenshots, cropped to the desktop's proportions
    linux = load("linux-desktop.jpg", fill: true)
    windows = load("windows-desktop.jpg", fill: true)
    linuxWarm = hueShift(linux, degrees: 35)
  }

  /// A picture from Assets/ (cwd is the package folder). `fill` crops it to the desktop's aspect.
  static func load(_ name: String, fill: Bool = false) -> CGImage {
    let url = URL(fileURLWithPath: FileManager.default.currentDirectoryPath).appendingPathComponent("Assets/" + name)
    guard let src = CGImageSourceCreateWithURL(url as CFURL, nil), let img = CGImageSourceCreateImageAtIndex(src, 0, nil) else {
      fatalError("missing asset \(name)")
    }
    guard fill else { return img }
    let target = DesktopSize.w / DesktopSize.h
    let w = CGFloat(img.width), h = CGFloat(img.height)
    var r = CGRect(x: 0, y: 0, width: w, height: h)
    if w / h > target { r.size.width = h * target; r.origin.x = (w - r.width) / 2 } else { r.size.height = w / target; r.origin.y = 0 }
    return img.cropping(to: r)!
  }

  nonisolated(unsafe) static var cache: [String: CGImage] = [:]
  /// A cached asset picture.
  static func pic(_ name: String) -> CGImage {
    if let c = cache[name] { return c }
    let i = load(name); cache[name] = i; return i
  }

  static func snapshot<V: View>(_ v: V) -> CGImage {
    let r = ImageRenderer(content: v.frame(width: DesktopSize.w, height: DesktopSize.h).environment(\.colorScheme, .light))
    r.scale = 2
    r.isOpaque = true
    return r.cgImage!
  }

  static func hueShift(_ img: CGImage, degrees: Double) -> CGImage {
    let ci = CIImage(cgImage: img)
    let f = CIFilter(name: "CIHueAdjust")!
    f.setValue(ci, forKey: kCIInputImageKey)
    f.setValue(degrees * .pi / 180, forKey: kCIInputAngleKey)
    let ctx = CIContext(options: [.workingColorSpace: CGColorSpace(name: CGColorSpace.sRGB)!])
    return ctx.createCGImage(f.outputImage!, from: ci.extent)!
  }
}

/// A texture shown at desktop size.
struct Tex: View {
  let image: CGImage
  var body: some View {
    Image(decorative: image, scale: 2).resizable().interpolation(.high)
      .frame(width: DesktopSize.w, height: DesktopSize.h)
  }
}
