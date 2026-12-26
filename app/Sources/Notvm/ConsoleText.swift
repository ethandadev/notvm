import AppKit
import SwiftUI

/// The console's text in a text view of AppKit's, which has a find bar and stays quick with a long log. The end stays
/// in view unless one scrolls up.
struct ConsoleTextView: NSViewRepresentable {
    let text: String
    /// Whether the view keeps to the newest message while it is at the end.
    var follows = true

    func makeNSView(context: Context) -> ConsoleScrollView {
        let view = ConsoleScrollView()
        view.show(text, follows: follows)
        return view
    }

    func updateNSView(_ view: ConsoleScrollView, context: Context) {
        view.show(text, follows: follows)
    }
}

/// The text view and the scroll view around it.
final class ConsoleScrollView: NSScrollView {
    let textView: ConsoleNSTextView
    private var follows = false
    /// Whether the end is to stay in view: until one scrolls up, and again once one is back at the end.
    private(set) var atEnd = true

    init() {
        // TextKit 1, laying out all of the text. Lazy layout only guesses the height, and the view jumps as the guess is
        // put right, under somebody reading further up. All of it is quick for the 20,000 bytes `readConsole` keeps, but
        // takes tens of seconds for a million lines: look here before raising that limit.
        textView = ConsoleNSTextView(usingTextLayoutManager: false)
        super.init(frame: .zero)
        textView.layoutManager?.allowsNonContiguousLayout = false
        textView.isEditable = false
        textView.isRichText = false
        textView.usesFindBar = true
        textView.isIncrementalSearchingEnabled = true
        textView.drawsBackground = false
        textView.font = .monospacedSystemFont(ofSize: NSFont.smallSystemFontSize, weight: .regular)
        textView.textColor = .labelColor
        textView.isVerticallyResizable = true
        textView.autoresizingMask = .width
        textView.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        textView.textContainer?.widthTracksTextView = true
        textView.setAccessibilityLabel(String(localized: "Console"))
        documentView = textView
        hasVerticalScroller = true
        autohidesScrollers = true
        drawsBackground = false
        contentView.postsBoundsChangedNotifications = true
        NotificationCenter.default.addObserver(self, selector: #selector(scrolled),
                                               name: NSView.boundsDidChangeNotification, object: contentView)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not made from a file") }

    @objc private func scrolled() {
        atEnd = contentView.bounds.maxY >= textView.frame.height - 4
    }

    override func tile() {
        // A new size moves the bounds without anybody having scrolled.
        let was = atEnd
        super.tile()
        atEnd = was
        if was && follows { scrollToEnd() }
    }

    func show(_ text: String, follows: Bool) {
        let turnedOn = follows && !self.follows
        self.follows = follows
        if turnedOn { atEnd = true }
        let stay = follows && atEnd
        guard let storage = textView.textStorage else { return }
        if textView.string != text {
            let change = Self.change(from: textView.string, to: text)
            // The height of the lines about to go from the start, so that what is read stays where it is.
            var gone: CGFloat = 0
            if !stay, change.dropped > 0, change.dropped < storage.length, let layout = textView.layoutManager {
                let glyph = layout.glyphIndexForCharacter(at: change.dropped)
                gone = layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).minY
            }
            storage.beginEditing()
            storage.deleteCharacters(in: NSRange(location: 0, length: change.dropped))
            storage.append(NSAttributedString(string: change.added, attributes: textView.typingAttributes))
            storage.endEditing()
            if gone > 0 {
                let at = contentView.bounds.origin
                contentView.scroll(to: NSPoint(x: at.x, y: max(0, at.y - gone)))
                reflectScrolledClipView(contentView)
            }
        } else if !turnedOn {
            return
        }
        if stay { scrollToEnd() }
        atEnd = stay || atEnd
    }

    private func scrollToEnd() {
        textView.scrollRangeToVisible(NSRange(location: (textView.string as NSString).length, length: 0))
    }

    /// How `old` becomes `new`: so much is dropped from its start, and `added` is put at its end. A log only grows, and
    /// the view holds the end of it, so this leaves what is on the screen, and what is selected, where it is.
    nonisolated static func change(from old: String, to new: String) -> (dropped: Int, added: String) {
        let old = old as NSString, new = new as NSString
        let all = (dropped: old.length, added: new as String)
        guard old.length > 0 else { return all }
        let tail = old.substring(from: max(0, old.length - 300))
        let found = new.range(of: tail, options: [.backwards, .literal])
        guard found.location != NSNotFound else { return all }
        let kept = NSMaxRange(found)
        guard kept <= old.length,
              old.substring(from: old.length - kept) == new.substring(to: kept) else { return all }
        return (old.length - kept, new.substring(from: kept))
    }
}

/// Finds with Command-F, which the menus of the app do not have.
final class ConsoleNSTextView: NSTextView {
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        let keys = event.modifierFlags.intersection([.command, .option, .control, .shift])
        guard keys == .command, event.charactersIgnoringModifiers == "f", window != nil else {
            return super.performKeyEquivalent(with: event)
        }
        window?.makeFirstResponder(self)
        find(.showFindInterface)
        return true
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        let menu = super.menu(for: event) ?? NSMenu()
        let item = NSMenuItem(title: String(localized: "Find…"), action: #selector(showFindBar), keyEquivalent: "")
        item.target = self
        menu.insertItem(item, at: 0)
        return menu
    }

    @objc private func showFindBar() { find(.showFindInterface) }

    private func find(_ action: NSTextFinder.Action) {
        let item = NSMenuItem()
        item.tag = action.rawValue
        performTextFinderAction(item)
    }
}
