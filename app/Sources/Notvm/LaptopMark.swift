import AppKit

/// The app's icon in one colour, for the menu bar: a laptop with the ≠ cut out of its screen. The menu bar gives it its
/// colour. Its edges lie on whole points, so that it is sharp on a screen that is not Retina too.
@MainActor enum LaptopMark {
    static let image: NSImage = {
        let image = NSImage(size: NSSize(width: 24, height: 16), flipped: true) { _ in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: screen, xRadius: 2.25, yRadius: 2.25).fill()
            base.fill()
            NSGraphicsContext.current?.compositingOperation = .destinationOut
            for stroke in notEqual { stroke.fill() }
            return true
        }
        image.isTemplate = true
        return image
    }()

    private nonisolated static let screen = NSRect(x: 3, y: 0, width: 18, height: 12)

    /// Two bars and a leaning slash with round ends, as in the icon.
    private nonisolated static var notEqual: [NSBezierPath] {
        [(-1.9, 0.0), (1.9, 0.0), (0.0, -62.0)].map { down, degrees in
            let stroke = NSBezierPath(roundedRect: NSRect(x: -4.75, y: -0.75, width: 9.5, height: 1.5), xRadius: 0.75, yRadius: 0.75)
            var place = AffineTransform(translationByX: screen.midX, byY: screen.midY + down)
            place.rotate(byDegrees: degrees)
            stroke.transform(using: place)
            return stroke
        }
    }

    /// What the laptop stands on: wider than the screen, and round only below.
    private nonisolated static var base: NSBezierPath {
        let (left, right, top, bottom, round) = (0.0, 24.0, 13.0, 15.5, 2.0)
        let path = NSBezierPath()
        path.move(to: NSPoint(x: left, y: top))
        path.line(to: NSPoint(x: right, y: top))
        path.appendArc(from: NSPoint(x: right, y: bottom), to: NSPoint(x: right - round, y: bottom), radius: round)
        path.appendArc(from: NSPoint(x: left, y: bottom), to: NSPoint(x: left, y: bottom - round), radius: round)
        path.close()
        return path
    }
}
