import AppKit
import Testing

@testable import Notvm

/// Serialized, as the switch is one for the process.
@MainActor @Suite(.serialized) struct StartAgainTests {
    private func on<T>(_ body: () async throws -> T) async rethrows -> T {
        UserDefaults.app.set(true, forKey: Settings.startAgain)
        defer { UserDefaults.app.removeObject(forKey: Settings.startAgain) }
        return try await body()
    }

    @Test func whatRanAtQuitIsStartedOnceAndWhatFailedIsNot() async throws {
        try await on {
            let engine = try Engine("again")
            let ran = try engine.add("Ran")
            let failed = try engine.add("Failed")
            let other = try engine.add("Other")
            await engine.library.looked()
            engine.library.stoppedWithError = [failed.id]
            engine.library.noteRunningAtQuit([ran.id, failed.id])
            engine.library.startWhatWasRunning()
            try await engine.ran()
            #expect(engine.runs.count == 1 && engine.runs[0].contains("Ran.img"))
            #expect(!engine.runs[0].contains(other.disk))
            engine.library.startWhatWasRunning()
            #expect(engine.library.processes.isEmpty)
        }
    }

    @Test func oneLeftRunningIsStartedOnlyAfterTheMacWasRestarted() async throws {
        try await on {
            let engine = try Engine("again-left")
            let machine = try engine.add("Left")
            await engine.library.looked()
            engine.library.noteRunningAtQuit([machine.id], left: true)
            engine.library.startWhatWasRunning(booted: .distantPast)
            #expect(engine.library.processes.isEmpty && engine.runs.isEmpty)
            engine.library.noteRunningAtQuit([machine.id], left: true)
            engine.library.startWhatWasRunning(booted: .distantFuture)
            try await engine.ran()
        }
    }

    @Test func oneThatStartsWithNotvmIsNotTriedTwice() async throws {
        try await on {
            let engine = try Engine("again-both")
            let machine = try engine.add("Both") { $0.startWithApp = true }
            await engine.library.looked()
            // The one start as notvm opened, which has ended.
            try await engine.ran()
            engine.library.noteRunningAtQuit([machine.id])
            engine.library.startWhatWasRunning()
            #expect(engine.library.processes.isEmpty && engine.runs.count == 1)
        }
    }

    @Test func offItNotesAndStartsNothing() async throws {
        let engine = try Engine("again-off")
        let machine = try engine.add("One")
        await engine.library.looked()
        engine.library.noteRunningAtQuit([machine.id])
        engine.library.startWhatWasRunning()
        #expect(engine.library.processes.isEmpty)
        #expect(Library.bootTime > .distantPast && Library.bootTime < .now)
    }
}
