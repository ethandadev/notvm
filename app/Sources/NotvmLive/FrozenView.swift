import AppKit
import VisionKit

/// The frozen picture made touchable: what lies over the machine's own picture, which its window holds still
/// underneath. It has the whole keyboard and pointer, so none of either reaches the machine.
@MainActor
final class FrozenView: NSView, ImageAnalysisOverlayViewDelegate {
    /// The machine's view underneath, which is told only of the modifier keys: it goes on counting them, so that it
    /// is not wrong about them afterwards. What it makes of them goes no further (`App::window_event`).
    private weak var under: NSView?
    private var picture: CGImage?
    private(set) var area: CGRect
    private(set) var holding: Holding
    private let tell: (Int32, String?) -> Void
    private(set) var overlay: ImageAnalysisOverlayView?
    private(set) var finds = Finds()
    private(set) var findViews: [FindView] = []
    let pill = Pill()
    private let edge = CALayer()
    private var monitor: Any?
    private var reading: Task<Void, Never>?
    private var gone = false
    private var mouseDown = false
    private var menuOpened = false
    private var still: Bool { NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }

    init(over under: NSView, picture: CGImage, at area: CGRect, held: Bool, tell: @escaping (Int32, String?) -> Void) {
        self.under = under
        self.picture = picture
        self.area = area
        self.tell = tell
        holding = Holding(since: held ? ProcessInfo.processInfo.systemUptime : nil)
        super.init(frame: under.bounds)
        autoresizingMask = [.width, .height]
        wantsLayer = true
        edge.borderWidth = 3
        edge.borderColor = NSColor.controlAccentColor.withAlphaComponent(0.85).cgColor
        layer?.addSublayer(edge)
        pill.done = { [weak self] in self?.leave() }
        addSubview(pill)
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
        setAccessibilityLabel("Frozen picture of the machine’s screen")
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }

    // MARK: Coming and going

    func begin() {
        guard let under, let picture else { return }
        under.addSubview(self)
        takeKeyboard()
        monitor = NSEvent.addLocalMonitorForEvents(matching: [
            .keyDown, .keyUp, .flagsChanged, .leftMouseDown, .leftMouseUp, .leftMouseDragged,
        ]) { [weak self] event in
            guard let self, event.window === self.window else { return event }
            return self.handle(event)
        }
        pill.say(.reading)
        layoutPicture()
        fade(in: true)
        reading = Task { [weak self] in
            // The two read the same picture at once: one makes its text selectable, the other finds the links.
            async let analysis = try? ImageAnalyzer().analyze(
                picture, orientation: .up, configuration: .init([.text, .machineReadableCode]))
            async let found = Task.detached(priority: .userInitiated) { Finds.read(picture) }.value
            let (read, links) = await (analysis, found)
            guard !Task.isCancelled, let self else { return }
            await self.show(read, links)
        }
    }

    func takeKeyboard() { window?.makeFirstResponder(self) }

    /// Forget the picture and give the keyboard and pointer back. Only a fading edge is left, which nothing reaches.
    func end() {
        guard !gone else { return }
        gone = true
        reading?.cancel()
        reading = nil
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        overlay?.analysis = nil
        overlay?.removeFromSuperview()
        overlay = nil
        findViews.forEach { $0.removeFromSuperview() }
        findViews = []
        finds = Finds()
        picture = nil
        if let under { window?.makeFirstResponder(under) }
        fade(in: false)
    }

    private func leave() {
        guard !gone else { return }
        tell(Told.done, nil)
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        gone ? nil : super.hitTest(point) ?? (frame.contains(point) ? self : nil)
    }

    // MARK: What is shown

    /// Put the picture's place anew: the window changed size.
    func place(_ area: CGRect) {
        self.area = area
        layoutPicture()
    }

    override func layout() {
        super.layout()
        layoutPicture()
    }

    private func layoutPicture() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        edge.frame = area.intersection(bounds)
        CATransaction.commit()
        overlay?.frame = area
        for view in findViews { view.frame = place(of: view.find.box).insetBy(dx: -2, dy: -2) }
        pill.fit(within: visible, avoiding: finds.lines.map(place(of:)))
    }

    private var visible: CGRect {
        let seen = area.intersection(bounds)
        return seen.isNull ? bounds : seen
    }

    /// A part of the picture as a place in this view.
    func place(of box: CGRect) -> CGRect {
        CGRect(x: area.minX + box.minX * area.width, y: area.minY + box.minY * area.height,
               width: box.width * area.width, height: box.height * area.height)
    }

    func show(_ analysis: ImageAnalysis?, _ found: Finds) async {
        guard let analysis else { return sayAndLeave(.failed) }
        let over = ImageAnalysisOverlayView(frame: area)
        over.delegate = self
        // Links and numbers are ours to handle: Apple's own open other programs, which this process may not.
        over.preferredInteractionTypes = [.textSelection, .imageSubject]
        over.isSupplementaryInterfaceHidden = true
        over.analysis = analysis
        overlay = over
        addSubview(over, positioned: .below, relativeTo: pill)
        finds = found
        findViews = found.finds.map { find in
            let view = FindView(find, over: over)
            view.follow = { [weak self] in self?.follow(find) }
            view.hover = { [weak self] on in self?.pill.say(on ? .hint(find.hint) : .ready) }
            addSubview(view, positioned: .below, relativeTo: pill)
            return view
        }
        layoutPicture()
        if !analysis.hasResults(for: .text), found.finds.isEmpty {
            // An object can still be lifted out of a photo, which takes a moment longer to find.
            let subjects = await over.subjects
            guard !gone else { return }
            if subjects.isEmpty { return sayAndLeave(.nothing) }
        }
        pill.say(.ready)
        layoutPicture()
        light(found.lines)
    }

    private func sayAndLeave(_ what: Pill.Words) {
        pill.say(what)
        layoutPicture()
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(1.8))
            self?.leave()
        }
    }

    private func fade(in coming: Bool) {
        guard !still, window != nil else {
            if !coming { removeFromSuperview() }
            return
        }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = coming ? 0.22 : 0.18
            alphaValue = coming ? 0 : 1
            animator().alphaValue = coming ? 1 : 0
        } completionHandler: { [weak self] in
            MainActor.assumeIsolated { if !coming { self?.removeFromSuperview() } }
        }
    }

    /// A light that passes once down the lines that can now be selected.
    private func light(_ lines: [CGRect]) {
        guard !still, let layer else { return }
        for line in lines.prefix(120) {
            let glow = CALayer()
            glow.frame = place(of: line).insetBy(dx: -3, dy: -2)
            glow.cornerRadius = 4
            glow.backgroundColor = NSColor.controlAccentColor.cgColor
            glow.opacity = 0
            layer.insertSublayer(glow, above: edge)
            let pass = CAKeyframeAnimation(keyPath: "opacity")
            pass.values = [0, 0.28, 0]
            pass.keyTimes = [0, 0.35, 1]
            pass.beginTime = CACurrentMediaTime() + line.minY * 0.35
            pass.duration = 0.55
            glow.add(pass, forKey: nil)
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) { glow.removeFromSuperlayer() }
        }
    }

    // MARK: Keys and clicks

    /// Something is selected or under way, which letting the picture go would lose.
    private var engaged: Bool {
        mouseDown || menuOpened || overlay?.hasActiveTextSelection == true || overlay?.highlightedSubjects.isEmpty == false
    }

    /// Take a key or click before anything else in the window does. Nil if that is the end of it, which it is for
    /// every key.
    func handle(_ event: NSEvent) -> NSEvent? {
        switch event.type {
        case .flagsChanged:
            under?.flagsChanged(with: event)
            return nil
        case .keyUp:
            if Self.isShortcut(event, whatever: true),
               holding.keyUp(at: event.timestamp, engaged: engaged) { leave() }
            return nil
        case .keyDown:
            press(event)
            return nil
        case .leftMouseDown, .leftMouseDragged, .leftMouseUp:
            mouseDown = event.type != .leftMouseUp
            return holding.isDown ? Self.plain(event) : event
        default:
            return event
        }
    }

    private func press(_ event: NSEvent) {
        guard !event.isARepeat else { return }
        let held = event.modifierFlags.intersection([.control, .option, .shift, .command])
        let letter = event.charactersIgnoringModifiers?.lowercased()
        switch (letter, event.keyCode) {
        case (_, 53): leave()
        case _ where Self.isShortcut(event): leave()
        // Whatever else is held: the shortcut may still be.
        case ("c", _) where held.contains(.command): copy(nil)
        case ("a", _) where held.contains(.command): selectAll(nil)
        case (_, 48) where held.subtracting(.shift).isEmpty: step(held.contains(.shift) ? -1 : 1)
        case (_, 36), (_, 76), (_, 49): if let chosen { follow(chosen.find) }
        default: break
        }
    }

    /// Control, Option and L: by the letter on the key, or its place where the layout has no such letter. Coming up,
    /// the others may be up `whatever`.
    static func isShortcut(_ event: NSEvent, whatever: Bool = false) -> Bool {
        let held = event.modifierFlags.intersection([.control, .option, .shift, .command])
        let typed = event.charactersIgnoringModifiers?.lowercased().unicodeScalars.first
        let isL = typed.map { $0.isASCII && $0.properties.isAlphabetic ? $0 == "l" : event.keyCode == 37 } ?? (event.keyCode == 37)
        return isL && (whatever || held == [.control, .option])
    }

    /// The click without Control and Option, which are down only for the shortcut: Control would make it a click of
    /// the right button, and nothing could be selected while the shortcut is held.
    static func plain(_ event: NSEvent) -> NSEvent {
        let held = event.modifierFlags.subtracting([.control, .option])
        guard held != event.modifierFlags else { return event }
        return NSEvent.mouseEvent(with: event.type, location: event.locationInWindow, modifierFlags: held,
                                  timestamp: event.timestamp, windowNumber: event.windowNumber, context: nil,
                                  eventNumber: event.eventNumber, clickCount: event.clickCount,
                                  pressure: event.pressure) ?? event
    }

    // Winit hands a key let go under Command straight to the window, past the monitor.
    override func keyUp(with event: NSEvent) { _ = handle(event) }
    override func keyDown(with event: NSEvent) {}
    override func flagsChanged(with event: NSEvent) {}
    override func performKeyEquivalent(with event: NSEvent) -> Bool { !gone }
    // Nor does anything else go on to the machine's view, which is the next to be asked.
    override func mouseDown(with event: NSEvent) {}
    override func mouseUp(with event: NSEvent) {}
    override func mouseDragged(with event: NSEvent) {}
    override func rightMouseDown(with event: NSEvent) {}
    override func rightMouseUp(with event: NSEvent) {}
    override func otherMouseDown(with event: NSEvent) {}
    override func otherMouseUp(with event: NSEvent) {}
    override func scrollWheel(with event: NSEvent) {}
    override func magnify(with event: NSEvent) {}

    // MARK: Taking things

    /// Where Command-C puts things; tests have one of their own.
    var clipboard = NSPasteboard.general

    @objc func copy(_ sender: Any?) {
        guard let overlay else { return }
        if overlay.hasActiveTextSelection {
            put(overlay.selectedText)
        } else if case let chosen = overlay.highlightedSubjects, !chosen.isEmpty {
            Task { [weak self] in
                guard let image = try? await overlay.image(for: chosen), let self, !self.gone else { return }
                self.clipboard.clearContents()
                self.clipboard.writeObjects([image])
                self.pill.say(.copied)
            }
        }
    }

    override func selectAll(_ sender: Any?) {
        guard let overlay, !overlay.text.isEmpty else { return }
        overlay.selectedRanges = [overlay.text.startIndex..<overlay.text.endIndex]
    }

    private func put(_ text: String) {
        clipboard.clearContents()
        clipboard.setString(text, forType: .string)
        pill.say(.copied)
        layoutPicture()
    }

    private func follow(_ find: Find) {
        if case .link(let url) = find.kind { tell(Told.link, url.absoluteString) } else { put(find.text) }
    }

    /// The link chosen with Tab.
    private(set) var chosen: FindView?

    private func step(_ by: Int) {
        guard !findViews.isEmpty else { return }
        let now = chosen.flatMap { chosen in findViews.firstIndex { $0 === chosen } }
        let next = now.map { ($0 + by + findViews.count) % findViews.count } ?? (by > 0 ? 0 : findViews.count - 1)
        chosen?.isChosen = false
        chosen = findViews[next]
        chosen?.isChosen = true
        pill.say(.hint(findViews[next].find.hint))
        layoutPicture()
    }

    // MARK: Apple's menu

    func overlayView(_ overlayView: ImageAnalysisOverlayView, updatedMenuFor menu: NSMenu, for event: NSEvent,
                     at point: CGPoint) -> NSMenu {
        menuOpened = true
        return FrozenMenu.trimmed(menu, selection: overlayView.selectedText) { [weak self] in self?.put($0) }
    }

    func overlayView(_ overlayView: ImageAnalysisOverlayView, shouldHandleKeyDownEvent event: NSEvent) -> Bool { false }
}

/// Apple's menu for what is under the pointer, with only what works from the machine's process, which may not start
/// or talk to other programs: Look Up, Translate, and copying. Sharing and searching the web are left out.
@MainActor
enum FrozenMenu {
    static func trimmed(_ menu: NSMenu, selection: String, copy: @escaping (String) -> Void) -> NSMenu {
        typealias Tag = ImageAnalysisOverlayView.MenuTag
        let kept = menu.items.filter { item in
            [Tag.copySubject, Tag.copyImage].contains(item.tag)
                // Look Up and Translate are Reveal's, and named alike in every language only by what they do.
                || item.action.map(NSStringFromSelector) == "_rvMenuItemAction"
        }
        menu.removeAllItems()
        for item in kept where item.tag != Tag.copySubject && item.tag != Tag.copyImage { menu.addItem(item) }
        if !selection.isEmpty {
            if !menu.items.isEmpty { menu.addItem(.separator()) }
            menu.addItem(ActionItem("Copy Text") { copy(selection) })
        }
        let pictures = kept.filter { $0.tag == Tag.copySubject || $0.tag == Tag.copyImage }
        if !pictures.isEmpty, !menu.items.isEmpty { menu.addItem(.separator()) }
        pictures.forEach(menu.addItem)
        return menu
    }
}

/// A menu's item that calls a closure.
final class ActionItem: NSMenuItem {
    private let act: () -> Void

    init(_ title: String, _ act: @escaping () -> Void) {
        self.act = act
        super.init(title: title, action: #selector(run), keyEquivalent: "")
        target = self
    }

    @available(*, unavailable) required init(coder: NSCoder) { fatalError() }
    @objc func run() { act() }
}
