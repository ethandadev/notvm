import AppKit

/// The words over the frozen picture: that it is one, what the pointer is on, and the way back.
@MainActor
final class Pill: NSVisualEffectView {
    enum Words: Equatable {
        case reading, ready, copied, nothing, failed
        case hint(String)

        var text: String {
            switch self {
            case .reading: "Reading the screen…"
            case .ready: "Screen frozen. The machine keeps running."
            case .copied: "Copied"
            case .nothing: "Nothing to select on this screen"
            case .failed: "This screen could not be read"
            case .hint(let text): text
            }
        }

        var symbol: String {
            switch self {
            case .reading, .ready: "text.viewfinder"
            case .copied: "checkmark"
            case .nothing, .failed: "viewfinder"
            case .hint: "cursorarrow.click"
            }
        }
    }

    private(set) var words = Words.reading
    var done: () -> Void = {}
    private let label = NSTextField(labelWithString: "")
    private let symbol = NSImageView()
    private let button = NSButton()
    private static let height = 40.0, margin = 16.0

    init() {
        super.init(frame: .zero)
        material = .hudWindow
        blendingMode = .withinWindow
        state = .active
        appearance = NSAppearance(named: .darkAqua)
        wantsLayer = true
        layer?.cornerRadius = Self.height / 2
        layer?.cornerCurve = .continuous
        layer?.masksToBounds = true
        // Legible over any picture, whatever the material makes of it.
        layer?.backgroundColor = NSColor.black.withAlphaComponent(0.62).cgColor
        layer?.borderWidth = 0.5
        layer?.borderColor = NSColor.white.withAlphaComponent(0.25).cgColor
        label.font = .systemFont(ofSize: 13, weight: .medium)
        label.textColor = .white
        label.lineBreakMode = .byTruncatingTail
        symbol.contentTintColor = .white
        symbol.setAccessibilityElement(false)
        button.title = "Done"
        button.bezelStyle = .push
        button.controlSize = .regular
        button.refusesFirstResponder = true
        button.toolTip = "Back to the live screen (Escape)"
        button.target = self
        button.action = #selector(press)
        [symbol, label, button].forEach(addSubview)
        say(.reading)
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    @objc private func press() { done() }

    func say(_ words: Words) {
        let said = self.words
        self.words = words
        label.stringValue = words.text
        symbol.image = NSImage(systemSymbolName: words.symbol, accessibilityDescription: nil)
        if words != said, let window {
            NSAccessibility.post(element: window, notification: .announcementRequested, userInfo: [
                .announcement: words.text, .priority: NSAccessibilityPriorityLevel.medium.rawValue,
            ])
        }
        // Where it is stays, and its middle with it.
        if frame.width > 0 { arrange(around: NSPoint(x: frame.midX, y: frame.midY)) }
    }

    private var room = CGRect.infinite

    /// Go to the first of the places in `room` that covers the least of the text.
    func fit(within room: CGRect, avoiding lines: [CGRect]) {
        self.room = room
        let size = wanted
        frame = CGRect(origin: Self.place(size, in: room, avoiding: lines), size: size)
        arrange(around: NSPoint(x: frame.midX, y: frame.midY))
    }

    /// The top left corner for something of `size`: below or above in the middle, or in a corner.
    static func place(_ size: CGSize, in room: CGRect, avoiding lines: [CGRect]) -> CGPoint {
        let (left, right) = (room.minX + margin, room.maxX - margin - size.width)
        let (top, bottom) = (room.minY + margin, room.maxY - margin - size.height)
        let middle = room.midX - size.width / 2
        let places = [(middle, bottom), (middle, top), (right, bottom), (right, top), (left, bottom), (left, top)]
            .map { CGPoint(x: $0.0, y: $0.1) }
        func covered(_ at: CGPoint) -> CGFloat {
            let box = CGRect(origin: at, size: size)
            return lines.reduce(0) { sum, line in
                let both = box.intersection(line)
                return both.isNull ? sum : sum + both.width * both.height
            }
        }
        var (best, least) = (places[0], covered(places[0]))
        for at in places.dropFirst() where covered(at) < least { (best, least) = (at, covered(at)) }
        return best
    }

    private var wanted: CGSize {
        let text = ceil(label.intrinsicContentSize.width) + 6, button = ceil(button.intrinsicContentSize.width)
        let width = 14 + 18 + 8 + text + 14 + button + 8
        return CGSize(width: min(width, max(120, room.width - 2 * Self.margin)), height: Self.height)
    }

    private func arrange(around middle: NSPoint) {
        let size = wanted
        var x = middle.x - size.width / 2
        if room.width < .infinity { x = max(room.minX + Self.margin, min(x, room.maxX - Self.margin - size.width)) }
        frame = CGRect(x: x, y: middle.y - size.height / 2, width: size.width, height: size.height)
        let across = ceil(button.intrinsicContentSize.width), high = button.intrinsicContentSize.height
        symbol.frame = CGRect(x: 14, y: (size.height - 18) / 2, width: 18, height: 18)
        button.frame = CGRect(x: size.width - across - 8, y: (size.height - high) / 2, width: across, height: high)
        let height = label.intrinsicContentSize.height
        label.frame = CGRect(x: 40, y: (size.height - height) / 2, width: max(0, button.frame.minX - 14 - 40), height: height)
    }

    // What is said is not to be selected through, and a click on it is not one on the picture.
    override func mouseDown(with event: NSEvent) {}
    override func rightMouseDown(with event: NSEvent) {}
    override func resetCursorRects() { addCursorRect(bounds, cursor: .arrow) }
}
