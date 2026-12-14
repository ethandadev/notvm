// Draws the picture behind the icons in the disk image's window, at 1x and 2x, for scripts/make-dmg.sh.
//
//   swift scripts/dmg-background.swift <folder> <width> <height> <app x> <Applications x> <icon y>
//
// Sizes and positions are in points, from the top left; x and y are where the middle of each icon goes. Writes
// background.png and background@2x.png into the folder. The Finder draws the icons and their names itself, so only
// what is around them is drawn here, and it stays light where the names are, which the Finder writes in black.

import CoreGraphics
import CoreText
import Foundation
import ImageIO
import UniformTypeIdentifiers

let arguments = CommandLine.arguments
let numbers = arguments.dropFirst(2).compactMap { Double($0) }.map { CGFloat($0) }
guard arguments.count == 7, numbers.count == 5 else {
    FileHandle.standardError.write(
        Data("usage: dmg-background.swift <folder> <width> <height> <app x> <Applications x> <icon y>\n".utf8))
    exit(2)
}
let folder = URL(fileURLWithPath: arguments[1], isDirectory: true)
let (width, height, appX, applicationsX, iconY) = (numbers[0], numbers[1], numbers[2], numbers[3], numbers[4])
// The picture goes on below the window's height: title bars differ between versions of macOS, and a window that shows a
// little more must not end in a white strip.
let bleed: CGFloat = 40
let srgb = CGColorSpace(name: CGColorSpace.sRGB)!

func colour(_ hex: UInt32, _ alpha: CGFloat = 1) -> CGColor {
    CGColor(colorSpace: srgb, components: [
        CGFloat((hex >> 16) & 0xff) / 255, CGFloat((hex >> 8) & 0xff) / 255, CGFloat(hex & 0xff) / 255, alpha,
    ])!
}

func gradient(_ stops: [(CGFloat, CGColor)]) -> CGGradient {
    CGGradient(colorsSpace: srgb, colors: stops.map(\.1) as CFArray, locations: stops.map(\.0))!
}

/// A soft round light: the colour in the middle, gone at the radius, with no edge to see.
func glow(_ context: CGContext, _ hex: UInt32, _ alpha: CGFloat, x: CGFloat, y: CGFloat, radius: CGFloat) {
    let stops = (0...8).map { step -> (CGFloat, CGColor) in
        let t = CGFloat(step) / 8
        return (t, colour(hex, alpha * pow(1 - t * t, 2)))
    }
    context.drawRadialGradient(
        gradient(stops), startCenter: CGPoint(x: x, y: y), startRadius: 0, endCenter: CGPoint(x: x, y: y),
        endRadius: radius, options: [])
}

/// The wave on the screen of notvm's icon, drawn faintly across the bottom of the window.
func wave(_ context: CGContext, top: CGFloat, points: [(CGFloat, CGFloat)], alpha: CGFloat) {
    // Through the points, as a smooth curve.
    let through = points.map { CGPoint(x: $0.0 * width, y: top + $0.1) }
    let path = CGMutablePath()
    path.move(to: through[0])
    for i in 0..<through.count - 1 {
        let before = through[max(i - 1, 0)], from = through[i], to = through[i + 1]
        let after = through[min(i + 2, through.count - 1)]
        path.addCurve(
            to: to,
            control1: CGPoint(x: from.x + (to.x - before.x) / 6, y: from.y + (to.y - before.y) / 6),
            control2: CGPoint(x: to.x - (after.x - from.x) / 6, y: to.y - (after.y - from.y) / 6))
    }
    path.addLine(to: CGPoint(x: width, y: height + bleed))
    path.addLine(to: CGPoint(x: 0, y: height + bleed))
    path.closeSubpath()
    context.saveGState()
    context.addPath(path)
    context.clip()
    context.drawLinearGradient(
        gradient([(0, colour(0x7b3fe4, alpha)), (0.55, colour(0xf5668b, alpha)), (1, colour(0xff8a5c, alpha))]),
        start: CGPoint(x: 0, y: top), end: CGPoint(x: width, y: top), options: [])
    context.restoreGState()
}

/// The arrow from the app to Applications, purple turning to coral as it goes.
func arrow(_ context: CGContext) {
    let middle = (appX + applicationsX) / 2
    let (tail, tip, arm): (CGFloat, CGFloat, CGFloat) = (middle - 54, middle + 54, 19)
    let path = CGMutablePath()
    path.move(to: CGPoint(x: tail, y: iconY))
    path.addLine(to: CGPoint(x: tip, y: iconY))
    path.move(to: CGPoint(x: tip - arm, y: iconY - arm))
    path.addLine(to: CGPoint(x: tip, y: iconY))
    path.addLine(to: CGPoint(x: tip - arm, y: iconY + arm))
    context.saveGState()
    context.addPath(path)
    context.setLineWidth(8)
    context.setLineCap(.round)
    context.setLineJoin(.round)
    context.replacePathWithStrokedPath()
    context.clip()
    context.drawLinearGradient(
        gradient([(0, colour(0x7b3fe4, 0.5)), (0.45, colour(0x8a45e6, 0.92)), (0.75, colour(0xe0609f)),
                  (1, colour(0xff7a59))]),
        start: CGPoint(x: tail - 4, y: iconY), end: CGPoint(x: tip + 4, y: iconY), options: [])
    context.restoreGState()
}

/// One line of the system font, centred on x, with its baseline at y.
func line(_ context: CGContext, _ text: String, size: CGFloat, weight: CGFloat, hex: UInt32, x: CGFloat, y: CGFloat) {
    let system = CTFontCreateUIFontForLanguage(.system, size, nil)!
    // The system font is a variable font: 'wght' is its weight axis.
    let descriptor = CTFontDescriptorCreateCopyWithVariation(
        CTFontCopyFontDescriptor(system), NSNumber(value: 0x7767_6874), weight)
    let font = CTFontCreateCopyWithAttributes(system, size, nil, descriptor)
    let attributes: [NSAttributedString.Key: Any] = [
        NSAttributedString.Key(kCTFontAttributeName as String): font,
        NSAttributedString.Key(kCTForegroundColorAttributeName as String): colour(hex),
        NSAttributedString.Key(kCTKernAttributeName as String): -0.012 * size,
    ]
    let set = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attributes))
    let length = CGFloat(CTLineGetTypographicBounds(set, nil, nil, nil))
    context.saveGState()
    // The context counts y downwards, and text would come out upside down.
    context.textMatrix = CGAffineTransform(scaleX: 1, y: -1)
    context.textPosition = CGPoint(x: x - length / 2, y: y)
    CTLineDraw(set, context)
    context.restoreGState()
}

func draw(scale: CGFloat, to file: URL) {
    let (wide, high) = (Int(width * scale), Int((height + bleed) * scale))
    let context = CGContext(
        data: nil, width: wide, height: high, bitsPerComponent: 8, bytesPerRow: 0, space: srgb,
        bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
    // Points, from the top left, as the Finder places the icons.
    context.translateBy(x: 0, y: CGFloat(high))
    context.scaleBy(x: scale, y: -scale)
    context.setAllowsFontSmoothing(false)
    context.setShouldSubpixelPositionFonts(true)
    context.setShouldSubpixelQuantizeFonts(false)

    context.drawLinearGradient(
        gradient([(0, colour(0xffffff)), (1, colour(0xf6f5f9))]),
        start: .zero, end: CGPoint(x: 0, y: height), options: [.drawsAfterEndLocation])
    glow(context, 0x9a5bff, 0.17, x: 20, y: -30, radius: 370)
    glow(context, 0x2f9bff, 0.08, x: width + 10, y: -50, radius: 320)
    glow(context, 0xff5fa2, 0.07, x: width * 0.56, y: height + 60, radius: 300)
    glow(context, 0xff7a59, 0.14, x: width + 10, y: height + 10, radius: 330)

    wave(context, top: height - 82,
         points: [(0, 22), (0.2, -2), (0.4, 30), (0.63, 12), (0.82, -10), (1, 4)], alpha: 0.09)
    wave(context, top: height - 52,
         points: [(0, 6), (0.22, 30), (0.45, 8), (0.66, 28), (0.85, 16), (1, -8)], alpha: 0.13)

    line(context, "Drag notvm to Applications", size: 24, weight: 640, hex: 0x1d1d1f, x: width / 2, y: 76)
    arrow(context)

    let destination = CGImageDestinationCreateWithURL(file as CFURL, UTType.png.identifier as CFString, 1, nil)!
    let dpi = [kCGImagePropertyDPIWidth: 72 * scale, kCGImagePropertyDPIHeight: 72 * scale] as CFDictionary
    CGImageDestinationAddImage(destination, context.makeImage()!, dpi)
    guard CGImageDestinationFinalize(destination) else {
        FileHandle.standardError.write(Data("dmg-background: cannot write \(file.path)\n".utf8))
        exit(1)
    }
}

draw(scale: 1, to: folder.appendingPathComponent("background.png"))
draw(scale: 2, to: folder.appendingPathComponent("background@2x.png"))
