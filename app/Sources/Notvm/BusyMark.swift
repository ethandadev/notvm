import AppKit

/// The menu bar icon with a dot beside the laptop, for when a machine is at work.
@MainActor enum BusyMark {
    static let image: NSImage = {
        let laptop = LaptopMark.image
        let size = NSSize(width: laptop.size.width + 7, height: laptop.size.height)
        let image = NSImage(size: size, flipped: true) { _ in
            laptop.draw(in: NSRect(origin: .zero, size: laptop.size))
            NSColor.black.setFill()
            NSBezierPath(ovalIn: NSRect(x: size.width - 5, y: 0, width: 5, height: 5)).fill()
            return true
        }
        image.isTemplate = true
        return image
    }()
}
