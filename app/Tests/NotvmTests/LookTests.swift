import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// The main window's content with a machine's page up, in a window that is never ordered in.
@MainActor
private func mainWindow(_ library: Library, width: CGFloat, height: CGFloat, toolbar: Bool = false) -> NSWindow {
    let view = ContentView()
        .environment(library)
        .environment(WiFi())
        .environment(Bluetooth())
        .environment(Connections())
        .frame(minWidth: 780, minHeight: 600)
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled],
                          backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    let host = NSHostingView(rootView: view)
    if toolbar { host.sceneBridgingOptions = [.toolbars] }
    window.contentView = host
    host.layoutSubtreeIfNeeded()
    return window
}

@MainActor
private func machine(_ keep: Keep, _ name: String = "Debian") throws -> Machine {
    let machine = Machine(name: name, system: .linux, disk: try keep.file("\(name).img", in: keep.disks).path)
    try keep.add(machine)
    keep.library.stillLife = true
    return machine
}

/// A banner that wraps must not make the page ask for more than the window has, which puts its top above the window.
@MainActor
@Test func aPageWithABannerFitsItsWindow() async throws {
    let keep = try Keep("tall-banner")
    let machine = try machine(keep)
    keep.library.scheduledFailures[machine.id] = "The disk could not be read because another program has it open."
    keep.library.page = .machine(machine.id)
    let window = mainWindow(keep.library, width: 940, height: 660)
    defer { window.contentView = NSView() }
    try await Task.sleep(for: .milliseconds(500))
    let host = try #require(window.contentView)
    #expect(host.fittingSize.height < 700)
}

/// What VoiceOver would find in a view: SwiftUI's own elements declare no protocol, and so are asked by name.
@MainActor
private struct Element {
    let object: NSObject

    private func value(_ key: String) -> Any? {
        object.responds(to: NSSelectorFromString(key)) ? object.value(forKey: key) : nil
    }

    var role: String { value("accessibilityRole") as? String ?? "" }
    var words: String { [value("accessibilityLabel"), value("accessibilityValue")].compactMap { $0 as? String }.joined(separator: " ") }
    var help: String { value("accessibilityHelp") as? String ?? "" }
    /// In the screen's coordinates.
    var frame: CGRect { (value("accessibilityFrame") as? NSValue)?.rectValue ?? .zero }
    var all: [Element] {
        [self] + (value("accessibilityChildren") as? [Any] ?? []).compactMap { $0 as? NSObject }
            .flatMap { Element(object: $0).all }
    }
}

/// SwiftUI describes its controls only once an assistive app asks; this asks as one would.
@MainActor
private func listen() {
    NSApplication.shared.setActivationPolicy(.prohibited)
    NSApplication.shared.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"),
                                 with: NSNumber(value: true), with: "AXEnhancedUserInterface")
}

@MainActor
private func window(of view: some View, width: CGFloat, height: CGFloat, dark: Bool = false) async throws -> NSWindow {
    listen()
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled],
                          backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
    window.contentView = NSHostingView(rootView: view.frame(width: width, height: height, alignment: .top)
        .background(Color(nsColor: .windowBackgroundColor)))
    window.contentView?.layoutSubtreeIfNeeded()
    try await Task.sleep(for: .milliseconds(900))
    return window
}

/// The contrast between the colour most of `rect` is, and the colour in it that is farthest from that.
@MainActor
private func contrast(in rect: CGRect, of window: NSWindow) throws -> Double {
    let view = try #require(window.contentView)
    let picture = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
    view.cacheDisplay(in: view.bounds, to: picture)
    let inWindow = window.convertFromScreen(rect)
    let scale = CGFloat(picture.pixelsWide) / view.bounds.width
    let columns = Int(inWindow.minX * scale)..<Int(inWindow.maxX * scale)
    let rows = Int((view.bounds.height - inWindow.maxY) * scale)..<Int((view.bounds.height - inWindow.minY) * scale)
    var found: [Double] = []
    for y in rows {
        for x in columns {
            guard let colour = picture.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
            func linear(_ part: CGFloat) -> Double {
                part <= 0.04045 ? Double(part) / 12.92 : pow((Double(part) + 0.055) / 1.055, 2.4)
            }
            found.append(0.2126 * linear(colour.redComponent) + 0.7152 * linear(colour.greenComponent)
                         + 0.0722 * linear(colour.blueComponent))
        }
    }
    try #require(!found.isEmpty)
    found.sort()
    let behind = found[found.count / 2]
    let words = found[found.count - 1] - behind > behind - found[0] ? found[found.count - 1] : found[0]
    return (max(behind, words) + 0.05) / (min(behind, words) + 0.05)
}

/// The words of the header are read over the glow of the machine's own screen, which may be all white.
@MainActor
@Test func theHeadersWordsAreReadOverAWhiteScreen() async throws {
    let keep = try Keep("glow")
    let machine = try machine(keep)
    let white = NSImage(size: CGSize(width: 96, height: 60), flipped: false) { rect in
        NSColor.white.setFill()
        rect.fill()
        return true
    }
    keep.library.pose(machine.id, .init(picture: white))
    let window = try await window(of: MachineHeader(machine: machine).environment(keep.library),
                                  width: 700, height: 232, dark: true)
    defer { window.contentView = NSView() }
    let found = Element(object: try #require(window.contentView)).all
    let stopped = try #require(found.first { $0.words == "Stopped" })
    #expect(try contrast(in: stopped.frame, of: window) >= 4.5)
}

/// A card with tags is taller than its neighbours, which must not move them down.
@MainActor
@Test func theCardsOfARowStartLevel() async throws {
    let keep = try Keep("level")
    var tagged = Machine(name: "Tagged", system: .linux, disk: try keep.file("t.img", in: keep.disks).path)
    tagged.tags = ["work"]
    try keep.add(tagged)
    _ = try machine(keep, "Plain")
    let window = try await window(of: OverviewView().environment(keep.library), width: 700, height: 600)
    defer { window.contentView = NSView() }
    let found = Element(object: try #require(window.contentView)).all
    let cards = ["Tagged, ", "Plain, "].compactMap { name in found.first { $0.words.hasPrefix(name) } }
    try #require(cards.count == 2)
    #expect(abs(cards[0].frame.maxY - cards[1].frame.maxY) < 1)
}

/// The panel of the large preview is as high as what it holds, so that the space round the screen is even.
@MainActor
@Test func theLargePreviewHugsItsScreen() async throws {
    let keep = try Keep("hugs")
    let machine = try machine(keep)
    keep.library.pose(machine.id, .init(running: true))
    let view = LargePreview(preview: Preview(machine: machine.id, order: [machine.id]))
        .environment(keep.library)
    let window = try await window(of: view, width: 900, height: 840)
    defer { window.contentView = NSView() }
    let found = Element(object: try #require(window.contentView)).all
    let close = try #require(found.first { $0.words.hasPrefix("Close") })
    let screen = try #require(found.first { $0.words.hasPrefix("No picture of") })
    #expect(close.frame.minY - screen.frame.maxY < 24)
}

/// An installer already downloaded has a menu beside its button, which must not move them off the row's title.
@MainActor
@Test func aKeptInstallersButtonsAreLevelWithItsName() async throws {
    let keep = try Keep("kept-level")
    keep.library.stillLife = true
    let kept = Installer.all[0]
    let other = Installer.all[1]
    keep.library.downloads.pose(kept, .offered(Samples.offer("debian.iso", 742, kept: true)))
    keep.library.downloads.pose(other, .offered(Samples.offer("ubuntu.iso", 3_160)))
    let window = try await window(of: InstallersView().environment(keep.library), width: 700, height: 700)
    defer { window.contentView = NSView() }
    let found = Element(object: try #require(window.contentView)).all
    func drop(_ installer: Installer, _ button: String) throws -> CGFloat {
        let title = try #require(found.first { $0.words == installer.name })
        let pressed = try #require(found.first { $0.role == "AXButton" && $0.words == "\(button) \(installer.name)" })
        return title.frame.midY - pressed.frame.midY
    }
    #expect(try abs(drop(kept, "Install") - drop(other, "Download and Install")) < 1.5)
}

/// The space a health banner keeps is under it, between it and the tabs of the page.
@MainActor
@Test func aBannerStandsClearOfWhatIsUnderIt() async throws {
    let keep = try Keep("banner-room")
    let machine = try machine(keep)
    keep.library.scheduledFailures[machine.id] = "no room"
    let view = VStack(spacing: 0) {
        HealthStrip(machine: machine, posed: Health.Facts())
        Text("under")
    }.environment(keep.library)
    let window = try await window(of: view, width: 600, height: 200)
    defer { window.contentView = NSView() }
    let found = Element(object: try #require(window.contentView)).all
    let dismiss = try #require(found.first { $0.words == "Dismiss" })
    let under = try #require(found.first { $0.words == "under" })
    // The banner's own 12 and the 8 after it.
    #expect(dismiss.frame.minY - under.frame.maxY >= 19)
}

/// With the palette or the large preview up, the menu that orders the cards is not to be reached behind it.
@MainActor
@Test func theSortMenuIsOutOfReachUnderWhatFloats() async throws {
    listen()
    let keep = try Keep("covered")
    let machine = try machine(keep)
    keep.library.page = .overview
    let window = mainWindow(keep.library, width: 900, height: 700, toolbar: true)
    defer { window.contentView = NSView() }
    /// Whether the toolbar's menu can be found in the item that holds it.
    func sort() async throws -> Bool {
        try await Task.sleep(for: .milliseconds(900))
        let item = try #require(window.toolbar?.items.first { $0.label == "Sort and group" })
        let held = Element(object: try #require(item.view)).all
        return held.contains { $0.role == "AXMenuButton" }
    }
    #expect(try await sort())
    keep.library.showingPalette = true
    #expect(try await !sort())
    keep.library.showingPalette = false
    keep.library.preview(machine.id)
    #expect(try await !sort())
}

/// A button that is only a symbol is at least 20 points each way, or it is hard to hit.
@MainActor
@Test func theMachinePagesSmallButtonsCanBeHit() async throws {
    let keep = try Keep("targets")
    var machine = Machine(name: "Debian", system: .linux, disk: try keep.file("a.img", in: keep.disks).path)
    machine.tags = ["work"]
    machine.developer = Machine.Developer(forward: "2222:22")
    try keep.add(machine)
    keep.library.stillLife = true
    let suite = "notvm.tests.targets.\(UUID().uuidString)"
    let store = try #require(UserDefaults(suiteName: suite))
    defer { UserDefaults.standard.removePersistentDomain(forName: suite) }
    var small: [String] = []
    var met: Set<String> = []
    let names = ["Copy the disk’s path", "Show the disk in Finder", "Remove the tag work",
                 "Remove the forwarding of port 2222", "No color", "Hide Checklist"]
    for tab in MachineTab.allCases {
        store.set(tab.rawValue, forKey: "machineTab")
        let view = MachineView(machine: machine).environment(keep.library).defaultAppStorage(store)
        let window = try await window(of: view, width: 700, height: 2400)
        defer { window.contentView = NSView() }
        for element in Element(object: try #require(window.contentView)).all where element.role == "AXButton" || element.role == "AXLink" {
            guard let name = names.first(where: { element.words == $0 }) else { continue }
            met.insert(name)
            if element.frame.width < 20 || element.frame.height < 20 { small.append("\(name) \(element.frame.size)") }
        }
    }
    #expect(small == [])
    #expect(met == Set(names))
}

/// A window that answers as the one in front, far off every screen: a click then does what it would there.
private final class FrontWindow: NSWindow {
    override var isKeyWindow: Bool { true }
    override var canBecomeKey: Bool { true }
}

private final class Number { var value = 4 }

/// A click on plus must not take the keyboard: the arrows, meant to scroll the page, would then undo it.
@MainActor
@Test func aClickOnAStepperDoesNotTakeTheKeyboard() async throws {
    let number = Number()
    let view = Form {
        ValueStepper(title: "Cores", shown: "cores", value: Binding { number.value } set: { number.value = $0 },
                     range: 1...8)
    }.formStyle(.grouped)
    // Without a title bar, which the system would not let off the screen. SwiftUI takes no click in a window that is
    // not ordered in.
    let window = FrontWindow(contentRect: NSRect(x: -30000, y: -30000, width: 500, height: 200),
                             styleMask: [.borderless], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    listen()
    window.contentView = NSHostingView(rootView: view.frame(width: 500, height: 200))
    window.orderBack(nil)
    defer {
        window.orderOut(nil)
        window.contentView = NSView()
    }
    try await Task.sleep(for: .milliseconds(900))
    let found = Element(object: try #require(window.contentView)).all
    // The capsule is read as one control; plus is its right half.
    let stepper = try #require(found.first { $0.role == "AXIncrementor" })
    let frame = window.convertFromScreen(stepper.frame)
    let before = window.firstResponder
    for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
        let event = try #require(NSEvent.mouseEvent(
            with: type, location: NSPoint(x: frame.maxX - 16, y: frame.midY), modifierFlags: [],
            timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil,
            eventNumber: 0, clickCount: 1, pressure: 1))
        window.sendEvent(event)
        try await Task.sleep(for: .milliseconds(100))
    }
    try await Task.sleep(for: .milliseconds(400))
    #expect(number.value == 5, "the click did not reach plus")
    #expect(window.firstResponder === before)
}

/// A running card's figures are text to VoiceOver, and do not count a time that has hardly begun.
@MainActor
@Test func aNewRunsFiguresAreTextAndSayNoMinutes() async throws {
    let keep = try Keep("figures")
    let machine = try machine(keep)
    keep.library.pose(machine.id, .init(
        running: true, usage: [Usage(cores: 1, memory: 1 << 30)], since: Date.now.addingTimeInterval(-12)))
    let window = try await window(of: UsageLine(machine: machine).environment(keep.library), width: 500, height: 60)
    defer { window.contentView = NSView() }
    let found = Element(object: try #require(window.contentView)).all
    let figures = try #require(found.first { $0.words.hasPrefix("Processor") })
    #expect(figures.role == "AXStaticText")
    #expect(!figures.words.contains("running for"), "\(figures.words)")
}

/// The tip that shows a long name whole is not to be read after the name a second time.
@MainActor
@Test func theMachinesNameIsReadOnce() async throws {
    let keep = try Keep("once")
    let machine = try machine(keep)
    let window = try await window(of: MachineHeader(machine: machine).environment(keep.library), width: 700, height: 232)
    defer { window.contentView = NSView() }
    let found = Element(object: try #require(window.contentView)).all
    let name = try #require(found.first { $0.role == "AXHeading" })
    #expect(name.words == "Debian")
    #expect(name.help == "")
}

/// Where a disk takes its whole size at once, the sheet starts at a size that fits and says so.
@MainActor
@Test func newMachineStartsAtASizeItsDriveCanHold() async throws {
    let keep = try Keep("new-stick")
    keep.library.stillLife = true
    keep.library.volumeHolding = { _ in DiskVolume(name: "Stick", format: "ExFAT", sparse: false, free: 40 << 30) }
    let window = try await window(of: NewMachineView { _ in }.environment(keep.library), width: 460, height: 640)
    defer { window.contentView = NSView() }
    let found = Element(object: try #require(window.contentView)).all
    #expect(found.contains { $0.words.contains("sets aside the whole disk") })
    #expect(found.contains { $0.role == "AXIncrementor" && $0.words.contains("\(keep.library.newDiskGigabytes) GB") })
}

/// A card's round button shuts the machine down with one click. Start is in the same place just before, so the second
/// click of a double-click on it must not.
@MainActor
@Test func aCardsButtonShutsDownWithOneClickButNotRightAfterStart() async throws {
    let keep = try Keep("card-button")
    let machine = try machine(keep)
    var pressed = 0
    keep.library.powerButton = { _, _ in pressed += 1 }
    let window = FrontWindow(contentRect: NSRect(x: -30000, y: -30000, width: 700, height: 600),
                             styleMask: [.borderless], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    listen()
    window.contentView = NSHostingView(
        rootView: OverviewView().environment(keep.library).frame(width: 700, height: 600))
    window.orderBack(nil)
    defer {
        window.orderOut(nil)
        window.contentView = NSView()
    }
    var beforeClick: @MainActor () -> Void = {}
    func click(_ name: String) async throws {
        try await Task.sleep(for: .milliseconds(1300))
        beforeClick()
        let found = Element(object: try #require(window.contentView)).all
        let button = try #require(found.first { $0.role == "AXButton" && $0.words.hasPrefix(name) }, "no \(name)")
        let frame = window.convertFromScreen(button.frame)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            let event = try #require(NSEvent.mouseEvent(
                with: type, location: NSPoint(x: frame.midX, y: frame.midY), modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil,
                eventNumber: 0, clickCount: 1, pressure: 1))
            window.sendEvent(event)
            try await Task.sleep(for: .milliseconds(60))
        }
        try await Task.sleep(for: .milliseconds(300))
    }
    func run(since: Date) {
        keep.library.pose(machine.id, .init(
            running: true, pid: 4242, usage: [Usage(cores: 0.2, memory: 1 << 30)], since: since))
    }
    // Started at the moment of the click.
    beforeClick = { run(since: .now) }
    run(since: .now)
    try await click("Shut down")
    #expect(pressed == 0)
    beforeClick = {}
    run(since: Date(timeIntervalSinceNow: -60))
    try await click("Shut down")
    #expect(pressed == 1)
}
