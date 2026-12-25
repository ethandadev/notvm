import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// A picture of one colour, as a machine would write its screen.
@MainActor private func writeScreen(_ path: String) throws {
    let rep = try #require(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 320, pixelsHigh: 200, bitsPerSample: 8,
                                            samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSColor.systemIndigo.setFill()
    NSRect(x: 0, y: 0, width: 320, height: 200).fill()
    NSGraphicsContext.restoreGraphicsState()
    try #require(rep.representation(using: .png, properties: [:])).write(to: URL(fileURLWithPath: path))
}

@MainActor
private func filming(_ name: String) throws -> (Keep, Machine) {
    let keep = try Keep(name)
    let machine = try keep.add(Machine(name: "Debian/\(name)", system: .linux, disk: try keep.file("a.img").path))
    keep.library.apply([machine.id: try #require(Control.Status("running 4242 \(machine.disk)"))])
    keep.library.control = { _, request, _ in
        // A machine found running is also asked about its ports.
        guard request.hasPrefix("screenshot ") else { return nil }
        let path = request.split(separator: " ", maxSplits: 2).last.map(String.init) ?? ""
        return (try? writeScreen(path)) == nil ? "cannot write it" : "ok"
    }
    return (keep, machine)
}

/// Serialized, since each looks for its own words among the few notices the window keeps.
@MainActor @Suite(.serialized) struct ScreenshotNoticeTests {
    @Test func aCopiedPictureCanBeDraggedOutUntilItsNoticeGoes() async throws {
        let (keep, machine) = try filming("copy")
        let clipboard = NSPasteboard.withUniqueName()
        defer { clipboard.releaseGlobally() }
        await keep.library.putScreenshot(of: machine.id, on: clipboard)
        let notice = try #require(Notices.shared.items.last { $0.text == "Screenshot copied" })
        let file = try #require(notice.file)
        #expect(clipboard.data(forType: .png) == (try Data(contentsOf: file)))
        #expect(file.path.hasPrefix(keep.library.shots.path + "/"))
        #expect(file.lastPathComponent == Library.screenshotName(of: machine.name))
        #expect(!file.lastPathComponent.contains("/"))
        #expect(notice.picture != nil)
        #expect(notice.actions.isEmpty)
        // Let go of over the window, it makes no machine.
        #expect(!keep.library.accept([file]))
        Notices.shared.dismiss(notice.id)
        #expect(!FileManager.default.fileExists(atPath: file.path))
    }

    @Test func aSavedPictureCanBeShownAndStays() async throws {
        let (keep, machine) = try filming("save")
        let url = keep.folder.appendingPathComponent("screen.png")
        await keep.library.saveScreenshot(of: machine.id, to: url)
        let notice = try #require(Notices.shared.items.last { $0.text == "Saved screenshot" })
        #expect(notice.file == url)
        #expect(notice.actions.map(\.title) == ["Show"])
        Notices.shared.dismiss(notice.id)
        #expect(FileManager.default.fileExists(atPath: url.path))
    }

    @Test func aPictureThatCouldNotBeTakenSaysNothingWasCopied() async throws {
        let (keep, machine) = try filming("none")
        keep.library.control = { _, _, _ in "this machine has no screen" }
        let clipboard = NSPasteboard.withUniqueName()
        defer { clipboard.releaseGlobally() }
        let before = Notices.shared.items.map(\.id)
        await keep.library.putScreenshot(of: machine.id, on: clipboard)
        #expect(Notices.shared.items.map(\.id).allSatisfy(before.contains))
        #expect(clipboard.data(forType: .png) == nil)
        #expect(keep.library.problem != nil)
    }

    @Test func aNoticeIsKeptWhileItIsHeld() async throws {
        // One of its own, which no other test's notices push out.
        let notices = Notices()
        let id = notices.post(Notice(text: "Held", symbol: "doc"), lasting: .milliseconds(40))
        notices.hold(id, for: .pointer)
        notices.hold(id, for: .sharing)
        notices.release(id, for: .pointer)
        try await Task.sleep(for: .milliseconds(200))
        #expect(notices.items.contains { $0.id == id })
        notices.release(id, for: .sharing)
        for _ in 0..<200 where notices.items.contains(where: { $0.id == id }) {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(!notices.items.contains { $0.id == id })
    }

    /// The notices with a picture, in light and dark. Drawn only when NOTVM_ACTION_SNAPSHOTS names a folder. Drawn in
    /// the process, so the glass may be missing.
    @Test(.enabled(if: ProcessInfo.processInfo.environment["NOTVM_ACTION_SNAPSHOTS"]?.isEmpty == false))
    func noticePictures() async throws {
        let (keep, machine) = try filming("pictures")
        for item in Notices.shared.items { Notices.shared.dismiss(item.id) }
        let clipboard = NSPasteboard.withUniqueName()
        defer { clipboard.releaseGlobally() }
        await keep.library.putScreenshot(of: machine.id, on: clipboard)
        await keep.library.saveScreenshot(of: machine.id, to: keep.folder.appendingPathComponent("screen.png"))
        Notices.shared.post(Library.stickNotice(["/tmp/a", "/tmp/b", "/tmp/c"], system: .linux),
                            symbol: "externaldrive", action: .init(title: "Eject") {}, lasting: .seconds(60))
        try await ActionPictures.draw(WorkingNotes().environment(keep.library), width: 700, height: 190, name: "notices")
        for item in Notices.shared.items { Notices.shared.dismiss(item.id) }
    }
}

/// Draws a view offscreen, light and dark, into the folder NOTVM_ACTION_SNAPSHOTS names.
@MainActor
enum ActionPictures {
    static func draw(_ view: some View, width: CGFloat, height: CGFloat, name: String) async throws {
        let out = URL(fileURLWithPath: ProcessInfo.processInfo.environment["NOTVM_ACTION_SNAPSHOTS"]!)
        try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        for (appearance, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
            let host = NSHostingView(rootView: view.frame(width: width, height: height)
                .background(Color(nsColor: .windowBackgroundColor)))
            host.appearance = NSAppearance(named: appearance)
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height),
                                  styleMask: .borderless, backing: .buffered, defer: false)
            window.appearance = host.appearance
            window.contentView = host
            try await Task.sleep(for: .milliseconds(500))
            try write(host, to: out.appendingPathComponent("\(name)-\(mode).png"))
        }
    }

    static func write(_ view: NSView, to file: URL) throws {
        view.layoutSubtreeIfNeeded()
        let picture = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: picture)
        try #require(picture.representation(using: .png, properties: [:])).write(to: file)
    }
}

@MainActor @Test func twoCopiesAskedForAtOnceBothArrive() async throws {
    let (keep, machine) = try filming("twice")
    var written = 0
    // The second is answered before the first is read.
    keep.library.control = { _, request, _ in
        // A machine found running is also asked about its ports.
        guard request.hasPrefix("screenshot ") else { return nil }
        let path = request.split(separator: " ", maxSplits: 2).last.map(String.init) ?? ""
        try? writeScreen(path)
        written += 1
        while written < 2 { try? await Task.sleep(for: .milliseconds(5)) }
        return "ok"
    }
    let clipboard = NSPasteboard.withUniqueName()
    defer { clipboard.releaseGlobally() }
    async let one: Void = keep.library.putScreenshot(of: machine.id, on: clipboard)
    async let two: Void = keep.library.putScreenshot(of: machine.id, on: clipboard)
    _ = await (one, two)
    #expect(keep.library.problem == nil)
}

@MainActor @Test func aHeldNoticeDoesNotGiveWayToNewerOnes() {
    let notices = Notices()
    let held = notices.post("Held")
    notices.hold(held, for: .sharing)
    for text in ["a", "b", "c", "d"] { notices.post(text) }
    #expect(notices.items.map(\.text) == ["Held", "c", "d"])
}
