import AppKit
import SwiftUI
import Testing

/// What the tests that press things in a window share. Such a window lies beneath the desktop picture and is clear as
/// glass, its sheets too: nothing shows, and the pointer and the keyboard of the Mac are left alone.

/// What VoiceOver would find in a view: SwiftUI's own elements declare no protocol, and so are asked by name.
@MainActor
struct Element {
    let object: NSObject

    private func value(_ key: String) -> Any? {
        object.responds(to: NSSelectorFromString(key)) ? object.value(forKey: key) : nil
    }

    var role: String { value("accessibilityRole") as? String ?? "" }
    var words: String { [value("accessibilityLabel"), value("accessibilityValue")].compactMap { $0 as? String }.joined(separator: " ") }
    /// `words`, or the title of a control that has no others.
    var text: String { words.isEmpty ? value("accessibilityTitle") as? String ?? "" : words }
    var help: String { value("accessibilityHelp") as? String ?? "" }
    var enabled: Bool { value("isAccessibilityEnabled") as? Bool ?? true }
    /// In the screen's coordinates.
    var frame: CGRect { (value("accessibilityFrame") as? NSValue)?.rectValue ?? .zero }
    var all: [Element] {
        [self] + (value("accessibilityChildren") as? [Any] ?? []).compactMap { $0 as? NSObject }
            .flatMap { Element(object: $0).all }
    }
}

/// SwiftUI describes its controls only once an assistive app asks; this asks as one would.
@MainActor
func listen() {
    NSApplication.shared.setActivationPolicy(.prohibited)
    NSApplication.shared.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"),
                                 with: NSNumber(value: true), with: "AXEnhancedUserInterface")
}

extension NSWindow {
    /// Out of the user's way for good: under the desktop picture, on the main display. Never far off the screen: Mission
    /// Control tries to arrange such a window with the others, and then shows none of them.
    func hideBeneathTheDesktop() {
        alphaValue = 0
        ignoresMouseEvents = true
        level = NSWindow.Level(rawValue: Int(CGWindowLevelForKey(.desktopWindow)) - 1)
        collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle]
    }
}

/// A window that answers as the one in front, though it lies beneath the desktop: a click then does what it would there.
final class FrontWindow: NSWindow {
    override var isKeyWindow: Bool { true }
    override var canBecomeKey: Bool { true }
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { frameRect }

    /// A window that shows `view`. SwiftUI takes no click in one that is not ordered in.
    convenience init(_ view: some View, width: CGFloat, height: CGFloat) {
        let screen = NSScreen.screens.first?.frame ?? .zero
        self.init(contentRect: NSRect(x: screen.minX + 40, y: screen.minY + 40, width: width, height: height),
                  styleMask: [.borderless], backing: .buffered, defer: false)
        isReleasedWhenClosed = false
        hideBeneathTheDesktop()
        listen()
        contentView = NSHostingView(rootView: view.frame(width: width, height: height, alignment: .top))
        orderBack(nil)
    }

    /// A question or a sheet of this window is as unseen as the window.
    private func hide(_ sheet: NSWindow) {
        sheet.hideBeneathTheDesktop()
    }

    override func beginSheet(_ sheet: NSWindow, completionHandler handler: ((NSApplication.ModalResponse) -> Void)? = nil) {
        hide(sheet)
        super.beginSheet(sheet, completionHandler: handler)
        hide(sheet)
    }

    override func beginCriticalSheet(_ sheet: NSWindow,
                                     completionHandler handler: ((NSApplication.ModalResponse) -> Void)? = nil) {
        hide(sheet)
        super.beginCriticalSheet(sheet, completionHandler: handler)
        hide(sheet)
    }

    /// Take it down, with what it asks.
    func dismiss() {
        if let sheet = attachedSheet {
            endSheet(sheet)
            sheet.orderOut(nil)
        }
        orderOut(nil)
        contentView = NSView()
    }
}

/// Wait until `done`, however long a busy Mac takes about it.
@MainActor
func until(_ what: String, _ done: () -> Bool) async throws {
    let end = ContinuousClock.now + .seconds(60)
    while !done() {
        try #require(ContinuousClock.now < end, "waited in vain: \(what)")
        try await Task.sleep(for: .milliseconds(20))
    }
}

extension NSWindow {
    var elements: [Element] { contentView.map { Element(object: $0).all } ?? [] }

    /// The first element of `role` that says `text`.
    func element(_ text: String, role: String = "AXButton") -> Element? {
        elements.first { $0.role == role && $0.text == text }
    }

    /// Every view in it of a kind.
    func views<V: NSView>(_ type: V.Type) -> [V] {
        func within(_ view: NSView) -> [V] { ((view as? V).map { [$0] } ?? []) + view.subviews.flatMap(within) }
        return contentView.map(within) ?? []
    }

    /// Press and let go at `point`, in the window's coordinates.
    @MainActor
    func click(at point: NSPoint) async throws {
        // A control of AppKit follows the mouse in a loop of its own, which events sent by hand would never end.
        var hit = contentView.flatMap { $0.hitTest($0.superview?.convert(point, from: nil) ?? point) }
        while let view = hit, !(view is NSControl) { hit = view.superview }
        if let control = hit as? NSControl {
            control.performClick(nil)
            return
        }
        // Both in one go: with an await between them the other tests get the main thread, for seconds on a busy Mac, and
        // the button is held down meanwhile. One that repeats, as a stepper's does, then counts on and on.
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            let event = try #require(NSEvent.mouseEvent(
                with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
            sendEvent(event)
        }
        // What the click changed is drawn once the main thread is let go.
        try await Task.sleep(for: .milliseconds(60))
    }

    /// Scroll to `frame`, in the window's coordinates, where a page holds it further down than it shows: a click there
    /// would hit nothing. How far down a thing is depends on the Mac, whose scroll bars, shown while a mouse is plugged
    /// in, take width from the text and make it longer.
    private func reveal(_ frame: NSRect) -> Bool {
        for scroll in views(NSScrollView.self) {
            guard let page = scroll.documentView else { continue }
            let place = page.convert(frame, from: nil)
            if page.bounds.contains(place), !scroll.documentVisibleRect.contains(place) {
                return page.scrollToVisible(place)
            }
        }
        return false
    }

    /// Click the middle of what `find` finds, once it is there, and wait for `done`. A click into a window that is
    /// still coming in is lost, as a person's would be, and is then made again. So `done` must be the first thing the
    /// click is seen to do, not the end of the work it starts.
    @MainActor
    func click(_ what: String, _ find: () -> Element?, until done: () -> Bool) async throws {
        try await until("\(what) to be there") { (find()?.frame.width ?? 0) > 0 }
        for _ in 0..<30 where !done() {
            guard var found = find() else { break }
            if reveal(convertFromScreen(found.frame)) {
                try await Task.sleep(for: .milliseconds(60))
                guard let moved = find() else { continue }
                found = moved
            }
            let frame = convertFromScreen(found.frame)
            try await click(at: NSPoint(x: frame.midX, y: frame.midY))
            let patience = ContinuousClock.now + .seconds(2)
            while !done(), ContinuousClock.now < patience { try await Task.sleep(for: .milliseconds(20)) }
        }
        try await until("what \(what) does", done)
    }

    /// Click the button that says `text`, and wait for `done`.
    @MainActor
    func press(_ text: String, until done: () -> Bool) async throws {
        try await click(text, { element(text) }, until: done)
    }

    /// Answer the question this window asks, with AppKit's own button, and wait for it to go. A destructive one takes
    /// no click made by hand.
    @MainActor
    func answer(_ title: String) async throws {
        try await until("a question with \(title)") {
            attachedSheet?.views(NSButton.self).contains { $0.title == title } == true
        }
        let sheet = try #require(attachedSheet)
        try #require(sheet.views(NSButton.self).first { $0.title == title }).performClick(nil)
        try await until("the question to go") { attachedSheet !== sheet }
    }
}
