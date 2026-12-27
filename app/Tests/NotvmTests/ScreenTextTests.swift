import AppKit
import CoreImage.CIFilterBuiltins
import SwiftUI
import Testing

@testable import Notvm

/// A white screen with large black `lines` on it, and a QR code holding `code`, as a PNG.
@MainActor
func screen(_ lines: [String] = [], code: String? = nil) throws -> Data {
    let rep = try #require(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 1200, pixelsHigh: 800, bitsPerSample: 8,
                                            samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
    let context = try #require(NSGraphicsContext(bitmapImageRep: rep))
    NSGraphicsContext.saveGraphicsState()
    defer { NSGraphicsContext.restoreGraphicsState() }
    NSGraphicsContext.current = context
    NSColor.white.setFill()
    NSRect(x: 0, y: 0, width: 1200, height: 800).fill()
    for (index, line) in lines.enumerated() {
        (line as NSString).draw(at: NSPoint(x: 60, y: 660 - CGFloat(index) * 120), withAttributes: [
            .font: NSFont.systemFont(ofSize: 72), .foregroundColor: NSColor.black,
        ])
    }
    if let code {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(code.utf8)
        let small = try #require(filter.outputImage).transformed(by: CGAffineTransform(scaleX: 10, y: 10))
        let image = try #require(CIContext().createCGImage(small, from: small.extent))
        context.cgContext.interpolationQuality = .none
        context.cgContext.draw(image, in: CGRect(x: 800, y: 60, width: image.width, height: image.height))
    }
    return try #require(rep.representation(using: .png, properties: [:]))
}

/// A running machine whose screen is `picture`.
@MainActor
final class Shown {
    let keep: Keep
    let machine: Machine
    let clipboard = NSPasteboard.withUniqueName()
    private(set) var opened: [URL] = []
    private(set) var written: [String] = []

    init(_ name: String, _ picture: Data, system: Machine.System = .linux, running: Bool = true,
         answer: String = "ok") throws {
        keep = try Keep(name)
        machine = try keep.add(Machine(name: "Debian \(name)", system: system, disk: try keep.file("a.img").path))
        if running {
            keep.library.apply([machine.id: try #require(Control.Status("running 4242 \(machine.disk)"))])
        }
        keep.library.control = { [weak self] _, request, _ in
            guard request.hasPrefix("screenshot ") else { return nil }
            let path = request.split(separator: " ", maxSplits: 2).last.map(String.init) ?? ""
            try? picture.write(to: URL(fileURLWithPath: path))
            self?.written.append(path)
            return answer
        }
        clipboard.clearContents()
        clipboard.setString("kept", forType: .string)
    }

    deinit { clipboard.releaseGlobally() }

    var copied: String? { clipboard.string(forType: .string) }

    /// Read the screen, and give the notice that was posted for it.
    @discardableResult
    func read() async -> Notice? {
        let before = Set(Notices.shared.items.map(\.id))
        await keep.library.putScreenText(of: machine.id, on: clipboard) { self.opened.append($0) }
        return Notices.shared.items.first { !before.contains($0.id) && $0.symbol == "text.viewfinder" }
    }

    /// Whether the pictures that were written are all gone.
    var leftNothing: Bool { !written.isEmpty && written.allSatisfy { !FileManager.default.fileExists(atPath: $0) } }

    var enabled: Bool {
        let menu = NSHostingMenu(rootView: CopyTextButton(library: keep.library, machine: machine))
        menu.update()
        return menu.items.first?.isEnabled == true
    }
}

/// Serialized, as all that look among the window's notices.
@MainActor @Suite(.serialized) struct ScreenTextTests {
    @Test func linesAreReadTopToBottomAndThenLeftToRight() {
        func line(_ text: String, x: Double, y: Double) -> ScreenText.Line {
            (text, CGRect(x: x, y: y, width: 0.2, height: 0.04))
        }
        // Counted from the bottom, and the two at about one height given right one first.
        let lines = [line("last", x: 0, y: 0.1), line("right", x: 0.5, y: 0.805), line("left", x: 0.1, y: 0.8),
                     line("under", x: 0, y: 0.75)]
        #expect(ScreenText.joined(lines) == "left\nright\nunder\nlast")
        #expect(ScreenText.joined([]) == "")
    }

    @Test func wordsAreCounted() {
        #expect(ScreenText.said(of: .init(text: "hello")) == "Copied 1 word from the screen")
        #expect(ScreenText.said(of: .init(text: "one two\n three")) == "Copied 3 words from the screen")
        #expect(ScreenText.said(of: .init()) == "No text found on the screen")
        let link = URL(string: "https://example.com/a")
        #expect(ScreenText.said(of: .init(text: "hello", link: link))
            == "Copied 1 word from the screen. A QR code leads to example.com.")
        #expect(ScreenText.said(of: .init(text: "a b", link: link))
            == "Copied 2 words from the screen. A QR code leads to example.com.")
        #expect(ScreenText.said(of: .init(link: link)) == "A QR code on the screen leads to example.com.")
    }

    @Test func onlyWebPagesWithAHostCount() {
        for payload in ["javascript:alert(1)", "file:///etc/passwd", "file://host/x", "hello there", "http:/path",
                        "https://", "ftp://example.com", "notvm://start/x", "https://a%0Ab.com/"] {
            #expect(ScreenText.link(from: payload) == nil, "\(payload)")
        }
        #expect(ScreenText.link(from: "HTTP://example.com") != nil)
        // The host is where it really goes, and a name in another script cannot pass for a Latin one.
        #expect(ScreenText.link(from: "https://apple.com@evil.test/x").flatMap(ScreenText.host) == "evil.test")
        #expect(ScreenText.link(from: "https://аррle.com/").flatMap(ScreenText.host)?.hasPrefix("xn--") == true)
    }

    @Test func textOnTheScreenIsReadAndCopied() async throws {
        let shown = try Shown("read", screen(["Hello from the machine", "Second line here"]))
        let notice = try #require(await shown.read())
        #expect(shown.copied == "Hello from the machine\nSecond line here")
        #expect(notice.text == "Copied 7 words from the screen")
        #expect(notice.actions.isEmpty)
        #expect(shown.leftNothing)
    }

    @Test func aScreenWithoutTextLeavesTheClipboard() async throws {
        let shown = try Shown("blank", screen())
        let notice = try #require(await shown.read())
        #expect(notice.text == "No text found on the screen")
        #expect(shown.copied == "kept")
        #expect(shown.leftNothing)
    }

    @Test func aCodeForAWebPageCanBeOpenedOrCopiedAndIsNotOpenedByItself() async throws {
        let shown = try Shown("code", screen(code: "https://example.com/a"))
        let notice = try #require(await shown.read())
        #expect(notice.text == "A QR code on the screen leads to example.com.")
        #expect(notice.actions.map(\.title) == ["Open Link", "Copy Link"])
        #expect(Notices.shared.wait(of: notice.id).map { $0 >= Notices.withAction } == true)
        #expect(shown.copied == "kept")
        #expect(shown.opened.isEmpty)
        Notices.shared.perform(notice, notice.actions[0])
        #expect(shown.opened.map(\.absoluteString) == ["https://example.com/a"])
        Notices.shared.perform(notice, notice.actions[1])
        #expect(shown.copied == "https://example.com/a")
    }

    @Test func textAndACodeAreBothSaid() async throws {
        let shown = try Shown("both", screen(["Scan me"], code: "https://example.com/a"))
        let notice = try #require(await shown.read())
        #expect(notice.text == "Copied 2 words from the screen. A QR code leads to example.com.")
        #expect(shown.copied == "Scan me")
    }

    @Test func otherCodesGiveNoLink() async throws {
        for (index, payload) in ["javascript:alert(1)", "file:///etc/passwd", "just words"].enumerated() {
            let shown = try Shown("other-\(index)", screen(code: payload))
            let notice = try #require(await shown.read())
            #expect(notice.text == "No text found on the screen", "\(payload)")
            #expect(notice.actions.isEmpty)
        }
    }

    @Test func aPictureThatCannotBeReadIsSaidAndRemoved() async throws {
        let shown = try Shown("broken", Data("no picture".utf8))
        #expect(await shown.read() == nil)
        #expect(shown.keep.library.problem == "Could not read the screen.")
        #expect(shown.copied == "kept")
        #expect(shown.leftNothing)
    }

    @Test func aPictureTheMachineCouldNotFinishIsRemoved() async throws {
        let shown = try Shown("half-written", Data("half".utf8), answer: "no space left")
        #expect(await shown.read() == nil)
        #expect(shown.keep.library.problem != nil)
        #expect(shown.leftNothing)
    }

    @Test func askingAgainWhileTheScreenIsReadDoesNothing() async throws {
        let shown = try Shown("twice", screen(["Once"]))
        let before = Set(Notices.shared.items.map(\.id))
        let asked = (0..<5).map { _ in Task { await shown.keep.library.putScreenText(of: shown.machine.id,
                                                                                   on: shown.clipboard) } }
        for one in asked { await one.value }
        #expect(shown.written.count == 1)
        // Of its own kind only: tests elsewhere post theirs meanwhile.
        #expect(Notices.shared.items.filter { !before.contains($0.id) && $0.symbol == "text.viewfinder" }.count == 1)
        // Once it is done, it can be asked for again.
        await shown.read()
        #expect(shown.written.count == 2)
    }

    /// More readings at once than Swift has threads for its tasks. Vision holds the thread it is called on while it
    /// waits for others: read on those threads, none of the readings ends, nor anything else that needs one.
    @Test func manyScreensCanBeReadAtOnce() async throws {
        let many = try (0..<ProcessInfo.processInfo.activeProcessorCount + 2).map {
            try Shown("many-\($0)", screen(["Hello"]))
        }
        // A thread of its own: with all of the others held, no time limit of a test would be seen to.
        let done = DispatchSemaphore(value: 0)
        Thread.detachNewThread {
            if done.wait(timeout: .now() + 120) == .timedOut { fatalError("the readings hold every thread for tasks") }
        }
        defer { done.signal() }
        let asked = many.map { shown in
            Task { await shown.keep.library.putScreenText(of: shown.machine.id, on: shown.clipboard) }
        }
        for one in asked { await one.value }
        #expect(many.allSatisfy { $0.copied == "Hello" })
    }

    @Test func theMenuItemNeedsARunningMachineWithAScreen() throws {
        #expect(try Shown("text-on", Data()).enabled)
        #expect(try !Shown("text-off", Data(), running: false).enabled)
        #expect(try !Shown("text-mac", Data(), system: .macos).enabled)
    }

    @Test func thePaletteHasIt() throws {
        let shown = try Shown("palette-text", Data())
        let command = try #require(PaletteCommand.screenText(of: shown.machine, in: shown.keep.library).first)
        #expect(command.id == "copy-text \(shown.machine.id)")
        #expect(command.title == "Copy Text from the Screen of \(shown.machine.name)")
        #expect(!command.queryOnly)
        #expect(NSImage(systemSymbolName: command.symbol, accessibilityDescription: nil) != nil)
        let all = PaletteCommand.all(in: shown.keep.library, hooks: .init())
        #expect(all.filter { $0.symbol == command.symbol }.map(\.id) == [command.id])
    }
}

@MainActor @Test func aPictureLeftWhileItWasBeingTakenGoesWhenTheAppIsOpenedAgain() throws {
    let keep = try Keep("left-pictures")
    let folder = keep.library.folder
    let id = UUID().uuidString
    let left = try ["\(id).\(UUID().uuidString).text.png", "\(id).\(UUID().uuidString).clip.png", "\(id).shot.png"]
        .map { try keep.file($0, in: folder) }
    let own = try keep.file("holiday.clip.png", in: folder)
    _ = Library()
    #expect(left.allSatisfy { !FileManager.default.fileExists(atPath: $0.path) })
    #expect(FileManager.default.fileExists(atPath: own.path))
}
