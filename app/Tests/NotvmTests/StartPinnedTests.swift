import AppKit
import Testing

@testable import Notvm

@MainActor @Suite(.serialized) struct StartPinnedTests {
    @Test func everyPinnedOneThatIsOffIsStarted() async throws {
        let engine = try Engine("pinned", status: nil)
        defer { engine.stop() }
        #expect(!engine.library.canStartPinned)
        _ = try engine.add("A") { $0.pinned = true }
        _ = try engine.add("B")
        _ = try engine.add("C") { $0.pinned = true; $0.template = true }
        let gone = try engine.add("D") { $0.pinned = true }
        try FileManager.default.removeItem(atPath: gone.disk)
        _ = try engine.add("E") { $0.pinned = true }
        #expect(PaletteCommand.startPinned(in: engine.library).count == 1)
        engine.library.startPinned()
        #expect(engine.library.running.count == 2)
        // The one that could not be is said, and did not stop the one after it.
        #expect(engine.library.problem?.contains("disk file is missing") == true)
        #expect(engine.library.canStartPinned)
    }

    @Test func itIsOffWhenAllOfThemRun() throws {
        let engine = try Engine("pinned-all", status: nil)
        defer { engine.stop() }
        _ = try engine.add("A") { $0.pinned = true }
        engine.library.startPinned()
        #expect(!engine.library.canStartPinned)
        #expect(PaletteCommand.startPinned(in: engine.library).isEmpty)
    }
}
