import AppKit
import SwiftUI
import Testing

@testable import Notvm

/// A running machine that counts the pictures asked of it.
@MainActor
private final class Posing {
    let keep: Keep
    let machine: Machine
    let clipboard = NSPasteboard.withUniqueName()
    private(set) var pictures = 0

    init(_ name: String, system: Machine.System = .linux, running: String? = "running") throws {
        keep = try Keep(name)
        machine = try keep.add(Machine(name: "Debian \(name)", system: system, disk: try keep.file("a.img").path))
        if let running {
            keep.library.apply([machine.id: try #require(Control.Status("\(running) 4242 \(machine.disk)"))])
        }
        keep.library.isMachine = { _ in true }
        keep.library.control = { [weak self] _, request, _ in
            guard request.hasPrefix("screenshot ") else { return nil }
            let path = request.split(separator: " ", maxSplits: 2).last.map(String.init) ?? ""
            try? Data("picture".utf8).write(to: URL(fileURLWithPath: path))
            self?.pictures += 1
            return "ok"
        }
    }

    deinit { clipboard.releaseGlobally() }

    var countdown: Notice? {
        Notices.shared.items.first { $0.text == "Taking a picture of “\(machine.name)” in 5 seconds" }
    }

    func take(after wait: Duration) {
        TimedScreenshots.shared.take(of: machine.id, in: keep.library, on: clipboard, after: wait)
    }

    var copied: Data? { clipboard.data(forType: .png) }

    var enabled: Bool {
        let menu = NSHostingMenu(rootView: TimedScreenshotButton(library: keep.library, machine: machine))
        menu.update()
        return menu.items.first?.isEnabled == true
    }
}

/// Serialized, as all that look among the window's notices.
@MainActor @Suite(.serialized) struct TimedScreenshotTests {
    @Test func thePictureIsTakenOnceAfterTheWait() async throws {
        let posing = try Posing("timed")
        posing.take(after: .milliseconds(200))
        let notice = try #require(posing.countdown)
        #expect(notice.symbol == "timer")
        #expect(notice.actions.map(\.title) == ["Cancel"])
        #expect(Notices.shared.wait(of: notice.id) != nil)
        #expect(posing.pictures == 0)
        try await until("copied") { posing.copied != nil }
        #expect(posing.pictures == 1)
        #expect(posing.countdown == nil)
    }

    @Test func askedTwiceItStartsOverAndTakesOne() async throws {
        let posing = try Posing("twice-timed")
        posing.take(after: .milliseconds(100))
        let first = try #require(posing.countdown?.id)
        posing.take(after: .milliseconds(300))
        #expect(!Notices.shared.items.contains { $0.id == first })
        try await until("copied") { posing.copied != nil }
        // Time for another to show itself.
        try await Task.sleep(for: .milliseconds(200))
        #expect(posing.pictures == 1)
    }

    @Test func cancelTakesNone() async throws {
        let posing = try Posing("cancelled")
        posing.take(after: .milliseconds(100))
        let notice = try #require(posing.countdown)
        Notices.shared.perform(notice)
        #expect(posing.countdown == nil)
        try await Task.sleep(for: .milliseconds(400))
        #expect(posing.pictures == 0)
        #expect(posing.copied == nil)
        #expect(posing.keep.library.problem == nil)
    }

    @Test func aMachineThatStopsIsLetBe() async throws {
        let posing = try Posing("stopping")
        posing.take(after: .milliseconds(200))
        posing.keep.library.isMachine = { _ in false }
        // Twice, as one missed answer does not yet count as stopped.
        posing.keep.library.apply([:])
        posing.keep.library.apply([:])
        #expect(!posing.keep.library.running.contains(posing.machine.id))
        try await until("the countdown is gone") { posing.countdown == nil }
        try await Task.sleep(for: .milliseconds(100))
        #expect(posing.pictures == 0)
        #expect(posing.keep.library.problem == nil)
    }

    @Test func aProcessThatHasJustGoneIsNotAsked() async throws {
        let posing = try Posing("gone")
        posing.take(after: .milliseconds(100))
        posing.keep.library.isMachine = { _ in false }
        try await until("the countdown is gone") { posing.countdown == nil }
        try await Task.sleep(for: .milliseconds(100))
        #expect(posing.pictures == 0)
        #expect(posing.keep.library.problem == nil)
    }

    @Test func theMenuItemNeedsARunningMachineWithAScreenThatGoesOn() throws {
        #expect(try Posing("menu-on").enabled)
        #expect(try !Posing("menu-off", running: nil).enabled)
        #expect(try !Posing("menu-paused", running: "paused").enabled)
        #expect(try !Posing("menu-mac", system: .macos).enabled)
    }

    @Test func thePaletteHasItOnceSomethingIsTyped() throws {
        let posing = try Posing("palette-timed")
        let command = try #require(PaletteCommand.timedScreenshot(of: posing.machine, in: posing.keep.library).first)
        #expect(command.id == "timed-screenshot \(posing.machine.id)")
        #expect(command.title == "Copy Screenshot of \(posing.machine.name) in 5 Seconds")
        #expect(command.queryOnly)
        #expect(NSImage(systemSymbolName: command.symbol, accessibilityDescription: nil) != nil)
        let all = PaletteCommand.all(in: posing.keep.library, hooks: .init())
        #expect(all.filter { $0.symbol == command.symbol }.map(\.id) == [command.id])
        let paused = try Posing("palette-paused", running: "paused")
        #expect(PaletteCommand.timedScreenshot(of: paused.machine, in: paused.keep.library).isEmpty)
    }
}
