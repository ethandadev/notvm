import AppKit
import SwiftUI
import Testing

@testable import Notvm

@MainActor
@Suite(.serialized)
struct ClipboardSendTests {
    /// A running machine that answers as `answers` says, by the first word of what it is asked.
    @MainActor final class Running {
        let keep: Keep
        let machine: Machine
        let pasteboard = NSPasteboard.withUniqueName()
        var answers = ["helper": "helper answering", "send": "ok", "usb-stick": "ok"]
        var asked: [String] = []

        init(_ name: String) throws {
            keep = try Keep(name)
            keep.library.stillLife = true
            var machine = Machine(name: "Debian \(name)", system: .linux, disk: try keep.file("a.img").path)
            machine.helper = true
            try keep.add(machine)
            self.machine = machine
            keep.library.apply([machine.id: try #require(Control.Status("running 4242 \(machine.disk)"))])
        }

        deinit { pasteboard.releaseGlobally() }

        func send() async {
            await keep.library.sendCopied(to: machine.id, from: pasteboard, sticks: true) { _, request, _ in
                self.asked.append(request)
                return self.answers[String(request.prefix { $0 != " " })]
            }?.value
        }

        var pictures: [String] {
            (try? FileManager.default.subpathsOfDirectory(atPath: keep.library.copiedPictures.path))?
                .filter { $0.hasSuffix(".png") } ?? []
        }

        func copyPicture() {
            let picture = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 2, pixelsHigh: 2, bitsPerSample: 8,
                                           samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                           colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
            pasteboard.clearContents()
            pasteboard.setData(picture.tiffRepresentation!, forType: .tiff)
        }
    }

    @Test func textAndNothingAreNotForSending() {
        let pasteboard = NSPasteboard.withUniqueName()
        defer { pasteboard.releaseGlobally() }
        pasteboard.clearContents()
        #expect(!ClipboardState.sendable(pasteboard))
        pasteboard.setString("hello", forType: .string)
        #expect(!ClipboardState.sendable(pasteboard))
        pasteboard.clearContents()
        pasteboard.writeObjects([URL(fileURLWithPath: "/tmp/a.txt") as NSURL])
        #expect(ClipboardState.sendable(pasteboard))
        pasteboard.clearContents()
        pasteboard.setData(Data([1]), forType: .png)
        #expect(ClipboardState.sendable(pasteboard))
    }

    @Test func textOnlySaysSoAndAsksNothing() async throws {
        let running = try Running("copied-text")
        running.pasteboard.clearContents()
        running.pasteboard.setString("hello", forType: .string)
        await running.send()
        #expect(running.asked.isEmpty)
        #expect(Notices.shared.items.contains { $0.text == "There is no picture or file on the clipboard" })
    }

    @Test func copiedFilesGoAsSendFilesSendsThem() async throws {
        let running = try Running("copied-files")
        let file = try running.keep.file("one.txt")
        running.pasteboard.clearContents()
        running.pasteboard.writeObjects([file as NSURL])
        await running.send()
        #expect(running.asked == ["helper", "send \(file.path)"])
        #expect(running.pictures.isEmpty)
        #expect(FileManager.default.fileExists(atPath: file.path))
    }

    @Test func aPictureForTheHelperIsKeptUntilTheMachineStops() async throws {
        let running = try Running("copied-helper")
        running.copyPicture()
        await running.send()
        let path = try #require(running.asked.last?.dropFirst("send ".count))
        #expect(path.hasSuffix(".png"))
        #expect((path as Substring).contains("/Picture "))
        let data = try Data(contentsOf: URL(fileURLWithPath: String(path)))
        #expect(data.starts(with: [0x89, 0x50, 0x4e, 0x47]))
        // It has to miss two answers before it counts as stopped.
        running.keep.library.apply([:])
        running.keep.library.apply([:])
        #expect(running.pictures.isEmpty)
    }

    @Test func aPictureOnAStickIsRemovedOnceItIsThere() async throws {
        let running = try Running("copied-stick")
        running.answers["helper"] = "helper off"
        running.copyPicture()
        await running.send()
        #expect(running.asked.last?.hasPrefix("usb-stick ro ") == true)
        #expect(running.pictures.isEmpty)
    }

    @Test func oneLeftByAnEarlierRunGoesUnlessItsMachineStillRuns() throws {
        let running = try Running("copied-sweep")
        let library = running.keep.library
        for id in [running.machine.id, UUID()] {
            let place = library.copiedPictures.appendingPathComponent(id.uuidString)
            try FileManager.default.createDirectory(at: place, withIntermediateDirectories: true)
            try Data().write(to: place.appendingPathComponent("Picture.png"))
        }
        library.discardCopiedPictures(keeping: library.running)
        #expect(try FileManager.default.contentsOfDirectory(atPath: library.copiedPictures.path)
            == [running.machine.id.uuidString])
    }

    @Test func theEntryIsGreyWhenTheClipboardHasOnlyText() async throws {
        let running = try Running("copied-menu")
        running.keep.library.page = .machine(running.machine.id)
        let state = ClipboardState.shared
        let own = state.pasteboard
        state.pasteboard = { running.pasteboard }
        defer { state.pasteboard = own }
        let menu = NSHostingMenu(rootView: SendCopiedButton(library: running.keep.library, machine: running.machine))
        func enabled() async throws -> Bool {
            try await Task.sleep(for: .milliseconds(100))
            menu.update()
            return try #require(menu.items.first).isEnabled
        }
        state.look()
        #expect(try await enabled() == false)
        running.copyPicture()
        state.look()
        #expect(try await enabled())
        running.pasteboard.clearContents()
        running.pasteboard.setString("hello", forType: .string)
        state.look()
        #expect(try await !enabled())
        #expect(ClipboardState.shows(menu))
        running.copyPicture()
        state.look()
        #expect(try await enabled())
    }

    @Test func thePaletteListsItOnlyWithSomethingToSend() throws {
        let running = try Running("copied-palette")
        let state = ClipboardState.shared
        let own = state.pasteboard
        state.pasteboard = { running.pasteboard }
        defer { state.pasteboard = own }
        func listed() -> [String] {
            state.look()
            return PaletteCommand.sendCopied(to: running.machine, in: running.keep.library).map(\.title)
        }
        running.pasteboard.clearContents()
        #expect(listed().isEmpty)
        running.copyPicture()
        #expect(listed() == ["Send What You Copied to Debian copied-palette"])
    }
}
