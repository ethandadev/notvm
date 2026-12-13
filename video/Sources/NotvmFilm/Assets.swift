import SwiftUI
import CoreImage

// Things drawn once per run: the wallpapers, and the two desktops rendered into textures at 2x
// the screen's size (3880x2458), so they stay sharp all the way through the push.

@MainActor enum Assets {
  static var linux: CGImage!
  static var linuxWarm: CGImage!
  static var windows: CGImage!

  static func prepare() {
    let w = Int(DesktopSize.w * 2), h = Int(DesktopSize.h * 2)
    let lw = Wallpaper.linux(width: w, height: h)
    let ww = Wallpaper.windows(width: w, height: h)
    linux = snapshot(LinuxDesktop(wallpaper: lw))
    windows = snapshot(WindowsDesktop(wallpaper: ww))
    linuxWarm = hueShift(linux, degrees: 35)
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
