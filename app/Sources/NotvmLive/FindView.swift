import AppKit

/// A link, number or address in the frozen picture: underlined, and clicked like one. A drag that begins on it still
/// selects text.
@MainActor
final class FindView: NSView {
    let find: Find
    /// The view that selects text, which is given what is not a click.
    private weak var text: NSView?
    var follow: () -> Void = {}
    var hover: (Bool) -> Void = { _ in }
    /// Reached with Tab.
    var isChosen = false { didSet { needsDisplay = true } }
    private var isHovered = false { didSet { needsDisplay = true } }
    /// The press that is not yet known to be a click or a drag.
    private var pressed: NSEvent?
    /// What a drag that began here was handed to.
    private weak var dragging: NSView?

    /// How far the pointer moves, in points, before a click is a drag.
    static let slack = 3.0

    init(_ find: Find, over text: NSView) {
        self.find = find
        self.text = text
        super.init(frame: .zero)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
                                       owner: self))
        if case .link(let url) = find.kind { toolTip = url.absoluteString }
        setAccessibilityElement(true)
        if case .link = find.kind { setAccessibilityRole(.link) } else { setAccessibilityRole(.button) }
        setAccessibilityLabel(find.hint)
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    override var isFlipped: Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        let accent = NSColor.controlAccentColor
        if isHovered || isChosen {
            accent.withAlphaComponent(0.22).setFill()
            NSBezierPath(roundedRect: bounds, xRadius: 4, yRadius: 4).fill()
        }
        accent.setFill()
        NSRect(x: 2, y: bounds.maxY - 2, width: bounds.width - 4, height: 1.5).fill()
        if isChosen {
            accent.setStroke()
            let ring = NSBezierPath(roundedRect: bounds.insetBy(dx: 1, dy: 1), xRadius: 4, yRadius: 4)
            ring.lineWidth = 2
            ring.stroke()
        }
    }

    override func resetCursorRects() { addCursorRect(bounds, cursor: .pointingHand) }

    override func mouseEntered(with event: NSEvent) {
        isHovered = true
        hover(true)
    }

    override func mouseExited(with event: NSEvent) {
        isHovered = false
        hover(false)
    }

    override func mouseDown(with event: NSEvent) { pressed = event }

    override func mouseDragged(with event: NSEvent) {
        if let dragging { return dragging.mouseDragged(with: event) }
        guard let pressed else { return }
        let (from, to) = (pressed.locationInWindow, event.locationInWindow)
        guard hypot(to.x - from.x, to.y - from.y) > Self.slack else { return }
        self.pressed = nil
        guard let target = under(pressed) else { return }
        dragging = target
        target.mouseDown(with: pressed)
        target.mouseDragged(with: event)
    }

    override func mouseUp(with event: NSEvent) {
        if let dragging {
            self.dragging = nil
            return dragging.mouseUp(with: event)
        }
        guard pressed != nil else { return }
        pressed = nil
        follow()
    }

    override func rightMouseDown(with event: NSEvent) { under(event)?.rightMouseDown(with: event) }
    override func accessibilityPerformPress() -> Bool {
        follow()
        return true
    }

    /// The part of the text's view that `event` is on.
    private func under(_ event: NSEvent) -> NSView? {
        guard let text, let above = text.superview else { return nil }
        return text.hitTest(above.convert(event.locationInWindow, from: nil))
    }
}
