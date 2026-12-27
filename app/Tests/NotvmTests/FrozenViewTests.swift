import AppKit
import Testing
import VisionKit

@testable import NotvmLive

/// Live Screen: how long the picture stays, that no key gets past it, what is found in it, and where it is put. In
/// windows that are never shown.
@Suite struct HoldingTests {
    /// Whether the picture goes when the key comes up then, and whether it still counts as held.
    private func letGo(_ holding: Holding, at time: TimeInterval, engaged: Bool = false) -> (goes: Bool, after: Holding) {
        var holding = holding
        let goes = holding.keyUp(at: time, engaged: engaged)
        return (goes, holding)
    }

    @Test func aHoldLastsWhileItIsHeldAndAShortPressStays() {
        let down = Holding(since: 10)
        #expect(down.isDown)
        #expect(letGo(down, at: 11).goes)
        let pressed = letGo(down, at: 10.2)
        #expect(!pressed.goes && !pressed.after.isDown)
        // A key that comes up later, as after another press, ends nothing.
        #expect(!letGo(pressed.after, at: 15).goes)
        let asked = Holding(since: nil)
        #expect(!asked.isDown)
        #expect(!letGo(asked, at: 99).goes)
    }

    @Test func whatWasSelectedKeepsThePicture() {
        let kept = letGo(Holding(since: 10), at: 15, engaged: true)
        #expect(!kept.goes && !kept.after.isDown)
    }
}

@Suite struct FindsTests {
    private func found(_ line: String) -> [String] {
        Finds.kinds(in: line).map { kind, range in
            switch kind {
            case .link(let url): "link \(url.absoluteString)"
            case .phone: "phone \(line[range])"
            case .email: "email \(line[range])"
            case .address: "address \(line[range])"
            }
        }
    }

    @Test func linksNumbersAndAddresses() {
        #expect(found("See https://www.debian.org/releases/ now") == ["link https://www.debian.org/releases/"])
        #expect(found("Call (415) 555-0132 or write to hello@example.com")
            == ["phone (415) 555-0132", "email hello@example.com"])
        #expect(found("1 Infinite Loop, Cupertino, CA 95014") == ["address 1 Infinite Loop, Cupertino, CA 95014"])
    }

    @Test func filesAndMachinesAddressesAreNone() {
        for line in ["sh install.sh", "see README.md", "inet 192.168.64.12/24 brd 192.168.64.255", "Error 0x80070057"] {
            #expect(found(line) == [], "\(line)")
        }
    }

    @Test func onlyPlainWebAddresses() throws {
        for wrong in ["file:///etc/passwd", "x-apple.systempreferences:a", "https://apple.com@evil.example/"] {
            #expect(URL(string: wrong).flatMap(Finds.host) == nil, "\(wrong)")
        }
        // A name in another script is shown in the form that cannot pass for a Latin one.
        #expect(URL(string: "https://аpple.com/").flatMap(Finds.host)?.hasPrefix("xn--") == true)
        #expect(found("Hit:1https://deb.debian.org/debian trixie") == ["link https://deb.debian.org/debian"])
        #expect(found("visit www.example.org/a") == ["link https://www.example.org/a"])
        let long = try #require(URL(string: "https://a.example/" + String(repeating: "b", count: 200)))
        #expect(Find.shown(long).hasPrefix("a.example/b") && Find.shown(long).count < 60)
        #expect(Find.shown(URL(string: "http://a.example/")!) == "http://a.example")
    }
}

@Suite struct GapsTests {
    /// Letters `#` and what is between them.
    private func gaps(_ drawn: String) -> [Range<Int>] { Gaps.gaps(in: drawn.map { $0 == "#" }, height: 20) }

    @Test func aSpaceIsMuchWiderThanWhatIsBetweenLetters() {
        #expect(gaps("..####.####..###......####.##..") == [16..<22])
        #expect(gaps("####..####..###..####") == [])
        // Two that were swallowed.
        #expect(gaps("###.###......####..##.......###").count == 2)
        #expect(gaps("") == [])
    }
}

/// A picture frozen over a view that notes what reaches it.
@MainActor
private final class Frozen {
    final class Under: NSView {
        var heard: [String] = []
        override var acceptsFirstResponder: Bool { true }
        override func keyDown(with event: NSEvent) { heard.append("down") }
        override func keyUp(with event: NSEvent) { heard.append("up") }
        override func flagsChanged(with event: NSEvent) { heard.append("flags") }
        override func mouseDown(with event: NSEvent) { heard.append("mouse") }
        override func rightMouseDown(with event: NSEvent) { heard.append("right") }
        override func scrollWheel(with event: NSEvent) { heard.append("wheel") }
    }

    let under = Under(frame: NSRect(x: 0, y: 0, width: 1000, height: 700))
    let window: NSWindow
    var told: [String] = []
    var view: FrozenView!
    let clipboard = NSPasteboard.withUniqueName()

    init(_ picture: CGImage, at area: CGRect = CGRect(x: 0, y: 37.5, width: 1000, height: 625), held: Bool = false) {
        window = NSWindow(contentRect: under.frame, styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = under
        view = FrozenView(over: under, picture: picture, at: area, held: held) { [unowned self] what, text in
            told.append(what == Told.done ? "done" : text ?? "")
        }
        view.clipboard = clipboard
        view.begin()
    }

    deinit { clipboard.releaseGlobally() }

    func ready() async throws {
        for _ in 0..<1500 where view.pill.words == .reading { try await Task.sleep(for: .milliseconds(20)) }
    }

    func key(_ type: NSEvent.EventType, _ letter: String, _ code: UInt16, _ held: NSEvent.ModifierFlags = [],
             at time: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        let event = NSEvent.keyEvent(with: type, location: .zero, modifierFlags: held, timestamp: time,
                                     windowNumber: window.windowNumber, context: nil, characters: letter,
                                     charactersIgnoringModifiers: letter, isARepeat: false, keyCode: code)!
        // Nil: the monitor lets no key go on.
        #expect(view.handle(event) == nil)
        // And were one to, the view that has the keyboard keeps it.
        if type == .keyDown { window.firstResponder?.keyDown(with: event) } else { window.firstResponder?.keyUp(with: event) }
    }

    func click(_ type: NSEvent.EventType, _ x: Double, _ y: Double, _ held: NSEvent.ModifierFlags = []) -> NSEvent {
        NSEvent.mouseEvent(with: type, location: NSPoint(x: x, y: 700 - y), modifierFlags: held, timestamp: 0,
                           windowNumber: window.windowNumber, context: nil, eventNumber: 1, clickCount: 1, pressure: 1)!
    }
}

@MainActor @Suite(.serialized) struct FrozenViewTests {
    @Test func noKeyReachesTheMachineAndEscapeLetsGo() {
        let frozen = Frozen(LivePictures.make("terminal"))
        #expect(frozen.window.firstResponder === frozen.view)
        frozen.key(.keyDown, "a", 0)
        frozen.key(.keyUp, "a", 0)
        frozen.key(.keyDown, "v", 9, .command)
        #expect(frozen.told == [] && frozen.under.heard == [])
        frozen.key(.keyDown, "\u{1b}", 53)
        #expect(frozen.told == ["done"])
        frozen.view.end()
        #expect(frozen.window.firstResponder === frozen.under)
        #expect(frozen.under.heard == [])
    }

    @Test func noClickReachesTheMachine() {
        let frozen = Frozen(LivePictures.make("terminal"))
        // On the picture, beside it, and on the words over it.
        for (x, y) in [(500.0, 300.0), (500, 5), (500, 630)] {
            let hit = frozen.under.hitTest(NSPoint(x: x, y: 700 - y))
            #expect(hit != nil && hit !== frozen.under)
            hit?.mouseDown(with: frozen.click(.leftMouseDown, x, y))
            hit?.rightMouseDown(with: frozen.click(.rightMouseDown, x, y))
        }
        #expect(frozen.under.heard == [])
        frozen.view.end()
        // Gone at once, though it still fades.
        #expect(frozen.under.hitTest(NSPoint(x: 500, y: 300)) === frozen.under)
    }

    @Test func theShortcutHeldPressedAndPressedAgain() {
        let now = ProcessInfo.processInfo.systemUptime
        let both: NSEvent.ModifierFlags = [.control, .option]
        let held = Frozen(LivePictures.make("terminal"), held: true)
        // Another key coming up is not the end of it; Control and Option may come up before L.
        held.key(.keyUp, "k", 40, both, at: now + 2)
        #expect(held.told == [])
        held.key(.keyUp, "l", 37, at: now + 2)
        #expect(held.told == ["done"])
        held.view.end()

        let pressed = Frozen(LivePictures.make("terminal"), held: true)
        pressed.key(.keyUp, "l", 37, both)
        #expect(pressed.told == [])
        pressed.key(.keyDown, "l", 37)
        #expect(pressed.told == [], "L alone is no shortcut")
        pressed.key(.keyDown, "l", 37, both)
        #expect(pressed.told == ["done"])
        pressed.view.end()
    }

    @Test func aClickWhileTheShortcutIsHeldIsAnOrdinaryOne() {
        let frozen = Frozen(LivePictures.make("terminal"), held: true)
        let click = frozen.view.handle(frozen.click(.leftMouseDown, 9, 9, [.control, .option, .shift]))
        #expect(click?.modifierFlags.intersection([.control, .option, .shift]) == .shift)
        #expect(click?.locationInWindow == NSPoint(x: 9, y: 691))
        frozen.view.end()
    }

    @Test(arguments: LivePictures.names, [false, true])
    func theTextOfAScreenIsReadAndCopied(name: String, dark: Bool) async throws {
        let frozen = Frozen(LivePictures.make(name, dark: dark))
        try await frozen.ready()
        #expect(frozen.view.pill.words == .ready)
        frozen.key(.keyDown, "a", 0, .command)
        frozen.key(.keyDown, "c", 8, .command)
        let copied = try #require(frozen.clipboard.string(forType: .string))
        let expected = ["terminal": ["Unable to locate package neofetch", "192.168.64.12"],
                        "installer": ["0x80070057", "Wählen Sie eine Sprache"],
                        "browser": ["Contact the Museum", "musée est ouvert"]][name]!
        for words in expected { #expect(copied.contains(words), "\(copied)") }
        let hints = ["terminal": ["Open deb.debian.org/debian"],
                     "installer": ["Open www.debian.org/releases/trixie/"],
                     "browser": ["Copy (415) 555-0132", "Copy hello@example.com", "Open www.example.org/tickets"]][name]!
        #expect(frozen.view.finds.finds.map(\.hint) == hints)
        if name == "terminal", let link = frozen.view.findViews.first {
            // Under the link alone, which begins 6 letters of 10.2 after the margin of 20, at 0.78 of its size.
            #expect(abs(link.frame.minX - (20 + 6 * 10.5) * 1000 / 1280) < 6)
        }
        frozen.view.end()
        #expect(frozen.view.finds == Finds() && frozen.view.overlay == nil)
    }

    @Test func aLinkIsOpenedOnlyByAClickAndANumberIsCopied() async throws {
        let frozen = Frozen(LivePictures.make("browser"))
        try await frozen.ready()
        let links = frozen.view.findViews
        try #require(links.count == 3)
        // Over the text it was found in: line two of the picture, at 220 of 1080, shown 0.52 as large and 37.5 lower.
        #expect(abs(links[0].frame.midY - (37.5 + 232.0 / 1080 * 625)) < 4)
        #expect(frozen.told == [])
        func press(_ view: FindView) {
            view.mouseDown(with: frozen.click(.leftMouseDown, view.frame.midX, view.frame.midY))
            view.mouseUp(with: frozen.click(.leftMouseUp, view.frame.midX, view.frame.midY))
        }
        press(links[0])
        #expect(frozen.clipboard.string(forType: .string) == "(415) 555-0132" && frozen.told == [])
        press(links[2])
        #expect(frozen.told == ["https://www.example.org/tickets"])
        // By the keyboard: Tab three times, and Return.
        for _ in 0..<3 { frozen.key(.keyDown, "\t", 48) }
        #expect(frozen.view.pill.words == .hint("Open www.example.org/tickets"))
        frozen.key(.keyDown, "\r", 36)
        #expect(frozen.told.count == 2)
        frozen.view.end()
    }

    @Test func aDragThatBeginsOnALinkIsNoClick() async throws {
        let frozen = Frozen(LivePictures.make("installer"))
        try await frozen.ready()
        let link = try #require(frozen.view.findViews.first)
        let (x, y) = (link.frame.minX + 4, link.frame.midY)
        link.mouseDown(with: frozen.click(.leftMouseDown, x, y))
        link.mouseDragged(with: frozen.click(.leftMouseDragged, x + 60, y))
        link.mouseUp(with: frozen.click(.leftMouseUp, x + 60, y))
        #expect(frozen.told == [])
        frozen.view.end()
    }

    /// More pictures at once than Swift has threads for its tasks. Vision holds the thread it is called on while it
    /// waits for others: read on those threads, none of the readings ends, nor anything else that needs one.
    @Test func manyPicturesCanBeReadAtOnce() async throws {
        // A thread of its own: with all of the others held, no time limit of a test would be seen to.
        let done = DispatchSemaphore(value: 0)
        Thread.detachNewThread {
            if done.wait(timeout: .now() + 120) == .timedOut { fatalError("the readings hold every thread for tasks") }
        }
        defer { done.signal() }
        let many = (0..<ProcessInfo.processInfo.activeProcessorCount + 2).map { _ in Frozen(LivePictures.make("terminal")) }
        for one in many { try await one.ready() }
        #expect(many.allSatisfy { $0.view.pill.words == .ready && !$0.view.finds.finds.isEmpty })
        many.forEach { $0.view.end() }
    }

    @Test func nothingFoundIsSaidAndThePictureLetGo() async throws {
        let frozen = Frozen(LivePictures.make("empty"))
        try await frozen.ready()
        #expect(frozen.view.pill.words == .nothing)
        try await Task.sleep(for: .seconds(2.5))
        #expect(frozen.told == ["done"])
        frozen.view.end()
    }

    @Test(.enabled(if: FileManager.default.fileExists(atPath: "/Library/User Pictures/Animals")))
    func anObjectIsFoundInAPhoto() async throws {
        let frozen = Frozen(LivePictures.make("photo"))
        try await frozen.ready()
        #expect(frozen.view.pill.words == .ready)
        #expect(await frozen.view.overlay?.subjects.count == 1)
        frozen.view.end()
    }

    /// The picture as it is seen while it is frozen, drawn only when NOTVM_LIVE_SNAPSHOTS names a folder for them:
    ///
    ///     NOTVM_LIVE_SNAPSHOTS=/tmp/live swift test --filter frozenPictures
    @Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_LIVE_SNAPSHOTS"]?.isEmpty == false))
    func frozenPictures() async throws {
        let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_LIVE_SNAPSHOTS"]!)
        try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        for name in LivePictures.names + ["photo", "empty"] {
            for dark in [false, true] {
                let picture = LivePictures.make(name, dark: dark)
                let frozen = Frozen(picture)
                frozen.window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
                try await frozen.ready()
                func write(_ state: String) async throws {
                    try await Task.sleep(for: .milliseconds(1500))
                    let bitmap = try #require(frozen.under.bitmapImageRepForCachingDisplay(in: frozen.under.bounds))
                    let context = try #require(NSGraphicsContext(bitmapImageRep: bitmap))
                    // What the window shows underneath, where the engine puts it.
                    context.cgContext.draw(picture, in: CGRect(x: 0, y: 37.5, width: 1000, height: 625))
                    let over = try #require(frozen.view.bitmapImageRepForCachingDisplay(in: frozen.view.bounds))
                    frozen.view.cacheDisplay(in: frozen.view.bounds, to: over)
                    try context.cgContext.draw(#require(over.cgImage), in: frozen.under.bounds)
                    context.flushGraphics()
                    try bitmap.representation(using: .png, properties: [:])?
                        .write(to: out.appendingPathComponent("\(name)-\(state)-\(dark ? "dark" : "light").png"))
                }
                try await write("ready")
                if let link = frozen.view.findViews.last {
                    link.mouseEntered(with: frozen.click(.mouseMoved, 0, 0))
                    try await write("hint")
                    link.mouseExited(with: frozen.click(.mouseMoved, 0, 0))
                    frozen.view.selectAll(nil)
                    try await write("selected")
                }
                frozen.view.end()
            }
        }
    }

    @Test func thePictureIsForgotten() async throws {
        weak var analysis: ImageAnalysis?
        weak var view: FrozenView?
        weak var picture: CGImage?
        do {
            let image = LivePictures.make("installer")
            picture = image
            let frozen = Frozen(image)
            try await frozen.ready()
            view = frozen.view
            analysis = frozen.view.overlay?.analysis
            #expect(analysis != nil && picture != nil)
            frozen.view.end()
        }
        for _ in 0..<250 where analysis != nil || view != nil || picture != nil { try await Task.sleep(for: .milliseconds(20)) }
        #expect(analysis == nil)
        #expect(view == nil)
        #expect(picture == nil)
    }

    @Test func theWordsGoWhereTheyCoverTheLeastText() {
        let room = CGRect(x: 0, y: 0, width: 1000, height: 600), size = CGSize(width: 300, height: 40)
        #expect(Pill.place(size, in: room, avoiding: []) == CGPoint(x: 350, y: 544))
        let below = CGRect(x: 0, y: 540, width: 1000, height: 60)
        #expect(Pill.place(size, in: room, avoiding: [below]) == CGPoint(x: 350, y: 16))
        #expect(Pill.place(size, in: room, avoiding: [below, CGRect(x: 0, y: 0, width: 690, height: 60)]) == CGPoint(x: 684, y: 16))
    }

    @Test func theMenuHasOnlyWhatWorks() {
        let menu = NSMenu()
        func add(_ title: String, _ tag: Int = 0, _ action: String? = nil) {
            let item = NSMenuItem(title: title, action: action.map(NSSelectorFromString), keyEquivalent: "")
            item.tag = tag
            menu.addItem(item)
        }
        add("Look Up", 0, "_rvMenuItemAction")
        add("Search With")
        add("Copy Subject", ImageAnalysisOverlayView.MenuTag.copySubject)
        add("Share Subject", ImageAnalysisOverlayView.MenuTag.shareSubject)
        var copied = ""
        let kept = FrozenMenu.trimmed(menu, selection: "words") { copied = $0 }
        #expect(kept.items.filter { !$0.isSeparatorItem }.map(\.title) == ["Look Up", "Copy Text", "Copy Subject"])
        (kept.items.first { $0.title == "Copy Text" } as? ActionItem)?.run()
        #expect(copied == "words")
    }
}
