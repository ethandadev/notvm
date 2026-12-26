import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// The menu bar's icon is to be read as a laptop: a screen, the ≠ cut out of it, and a wider base with air between.
@MainActor @Test(arguments: [1, 2]) func theMenuBarIconIsALaptop(scale: Int) throws {
    let mark = LaptopMark.image
    // The menu bar colours a template, and has room for one 18 points high.
    #expect(mark.isTemplate && mark.size.height <= 18 && mark.size.width >= 22)
    let (wide, high) = (Int(mark.size.width) * scale, Int(mark.size.height) * scale)
    let drawn = try #require(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: wide, pixelsHigh: high, bitsPerSample: 8,
                                              samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                              colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
    drawn.size = mark.size
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: drawn)
    mark.draw(in: NSRect(origin: .zero, size: mark.size))
    NSGraphicsContext.restoreGraphicsState()
    func ink(_ x: Int, _ y: Int) -> CGFloat { drawn.colorAt(x: x * scale, y: y * scale)?.alphaComponent ?? -1 }
    #expect(ink(5, 6) == 1 && ink(18, 6) == 1)
    #expect(ink(12, 6) < 0.5)
    #expect(ink(12, 12) == 0)
    #expect(ink(12, 14) == 1 && ink(1, 13) == 1)
    #expect(ink(1, 6) == 0)
}

/// The menu bar item with no machine running and with some. Drawn only when NOTVM_ACTION_SNAPSHOTS names a folder.
@MainActor
@Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_ACTION_SNAPSHOTS"]?.isEmpty == false))
func menuBarItemPictures() async throws {
    let items = HStack(spacing: 18) {
        MenuBarLabel(running: 0)
        MenuBarLabel(running: 2)
        MenuBarLabel(running: 12)
        Image(systemName: "wifi")
        Image(systemName: "battery.75percent")
    }
    try await ActionPictures.draw(items.font(.system(size: 14)), width: 240, height: 24, name: "menu-bar-item")
}
