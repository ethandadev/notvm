import SwiftUI
import ImageIO
import Metal

// Textures made once: the project's own screenshots (cropped and sharpened up), the app icon,
// and the laptop's faces.

struct Picture {
  let tex: MTLTexture
  let size: CGSize
}

enum Art {
  nonisolated(unsafe) static var linux: Picture!        // desktop, cropped to the laptop screen's shape
  nonisolated(unsafe) static var windows: Picture!
  nonisolated(unsafe) static var windowsWide: Picture!  // 16:9, for filling the frame
  nonisolated(unsafe) static var app: Picture!          // the app's library window, transparent corners
  nonisolated(unsafe) static var welcome: Picture!      // the app's welcome screen
  nonisolated(unsafe) static var overview: Picture!     // the app's All Machines page, one column of cards
  nonisolated(unsafe) static var palette: Picture!      // the app's command palette
  nonisolated(unsafe) static var icon: Picture!
  nonisolated(unsafe) static var lidFront: Picture!
  nonisolated(unsafe) static var lidBack: Picture!
  nonisolated(unsafe) static var deck: Picture!
  nonisolated(unsafe) static var edge: Picture!

  @MainActor static func prepare() {
    linux = picture(load("linux-desktop.jpg"), aspect: nil, width: 2400)      // 16:10, the screen's shape
    windows = picture(load("windows-desktop.jpg"), aspect: nil, width: 2400)
    // filling the frame: everything below the two icons in the top corners, so none is cut in half,
    // at its full width (the 1% this stretches it to 16:9 does not show)
    let wide = load("windows-desktop.jpg")
    let top = (CGFloat(wide.height) * 0.115).rounded()
    let below = wide.cropping(to: CGRect(x: 0, y: top, width: CGFloat(wide.width), height: CGFloat(wide.height) - top))!
    windowsWide = Picture(tex: GPU.shared.texture(below, width: 2560, height: 1440), size: CGSize(width: 2560, height: 1440))
    app = picture(load("app-library.png"), aspect: nil, width: 1880)
    welcome = picture(load("welcome.png"), aspect: nil, width: 1440)
    overview = picture(load("app-overview.png"), aspect: nil, width: 1560)
    palette = picture(load("app-palette.png"), aspect: nil, width: 1880)
    icon = picture(load("icon-1024.png"), aspect: nil, width: 1024)
    lidFront = face(LidFrontFace(), w: Mac.L, h: Mac.H)
    lidBack = face(LidBackFace(), w: Mac.L, h: Mac.H)
    deck = face(DeckFace(), w: Mac.L, h: Mac.D)
    edge = face(EdgeFace(), w: 0.99 * Mac.L, h: Mac.T)
  }

  /// A picture from Assets/ (cwd is the package folder).
  static func load(_ name: String) -> CGImage {
    let url = URL(fileURLWithPath: FileManager.default.currentDirectoryPath).appendingPathComponent("Assets/" + name)
    guard let src = CGImageSourceCreateWithURL(url as CFURL, nil), let img = CGImageSourceCreateImageAtIndex(src, 0, nil) else {
      fatalError("missing asset \(name)")
    }
    return img
  }

  /// Crops to `aspect` (the crop anchored at `anchorY` down the picture) and resamples to `width`.
  static func picture(_ img: CGImage, aspect: CGFloat?, width: Int, anchorY: CGFloat = 0.5) -> Picture {
    var c = img
    if let a = aspect {
      let w = CGFloat(img.width), h = CGFloat(img.height)
      var r = CGRect(x: 0, y: 0, width: w, height: h)
      if w / h > a { r.size.width = (h * a).rounded(); r.origin.x = ((w - r.width) / 2).rounded() }
      else { r.size.height = (w / a).rounded(); r.origin.y = ((h - r.height) * anchorY).rounded() }
      c = img.cropping(to: r)!
    }
    let h = Int((CGFloat(width) * CGFloat(c.height) / CGFloat(c.width)).rounded())
    let t = GPU.shared.texture(c, width: width, height: h)
    return Picture(tex: t, size: CGSize(width: width, height: h))
  }

  @MainActor static func face<V: View>(_ v: V, w: Double, h: Double, scale: CGFloat = 1.5) -> Picture {
    let r = ImageRenderer(content: v.frame(width: w, height: h).environment(\.colorScheme, .light))
    r.scale = scale
    r.isOpaque = false
    let img = r.cgImage!
    return Picture(tex: GPU.shared.texture(img), size: CGSize(width: w, height: h))
  }
}
