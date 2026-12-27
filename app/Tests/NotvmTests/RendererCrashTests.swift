import Foundation
import Testing
@testable import Notvm

/// A machine whose 3D renderer crashes twice in a row goes on without 3D, and the app says so.
@Suite @MainActor struct RendererCrashTests {
    private let line = "[    4.2] a line of the system\n[notvm] the 3D renderer crashed\n"

    /// A library in `folder`, never the user's.
    private func library(in folder: URL) -> Library {
        setenv("NOTVM_LIBRARY", folder.appendingPathComponent("lib").path, 1)
        let library = Library()
        library.machineLogs = folder.appendingPathComponent("logs")
        return library
    }

    private func machine(in folder: URL, _ change: (inout Machine) -> Void = { _ in }) throws -> (Library, UUID) {
        let library = self.library(in: folder)
        let disk = folder.appendingPathComponent("m.img")
        try Data("disk".utf8).write(to: disk)
        let id = try #require(library.add(disk: disk))
        var machine = now(library, id)
        (machine.system, machine.graphics, machine.acceleration) = (.linux, true, true)
        change(&machine)
        library.update(machine)
        return (library, id)
    }

    private func withFolder(_ body: (URL) throws -> Void) throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("renderer-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        try body(folder)
    }

    private func run(_ library: Library, _ id: UUID, printing console: String, status: Int32) throws {
        library.problem = nil
        try FileManager.default.createDirectory(at: library.machineLogs, withIntermediateDirectories: true)
        try Data(console.utf8).write(to: library.machineLogs.appendingPathComponent("\(id.uuidString).log"))
        library.loadConsole(id)
        library.ended(id, status: status)
    }

    private func now(_ library: Library, _ id: UUID) -> Machine {
        library.machines.first { $0.id == id }!
    }

    @Test func theSecondCrashInARowTurns3DOff() throws {
        try withFolder { folder in
            let (library, id) = try machine(in: folder)
            try run(library, id, printing: line, status: 11)
            #expect(now(library, id).acceleration)
            #expect(library.problem?.contains("If they crash once more") == true && library.problemMachine == id)
            try run(library, id, printing: line, status: 11)
            #expect(!now(library, id).acceleration)
            #expect(library.problem == Library.without3D)
            #expect(library.commandLine(now(library, id)).contains("NOTVM_3D") == false)

            // Turned on again it has two tries again, also in the list as it was saved.
            var again = now(library, id)
            #expect(again.rendererCrashes == nil)
            again.acceleration = true
            library.update(again)
            try run(library, id, printing: line, status: 11)
            #expect(now(library, id).acceleration)
            #expect(now(self.library(in: folder), id).rendererCrashes == 1)
        }
    }

    @Test func aRunThatEndsWellForgetsTheCrashBeforeIt() throws {
        try withFolder { folder in
            let (library, id) = try machine(in: folder)
            for _ in 0..<3 {
                try run(library, id, printing: line, status: 11)
                try run(library, id, printing: "[notvm] the guest powered off\n", status: 0)
                #expect(library.problem == nil)
            }
            // Another error says nothing of the renderer, for or against it.
            try run(library, id, printing: line, status: 11)
            try run(library, id, printing: "notvm: the disk is full\n", status: 1)
            #expect(now(library, id).acceleration && now(library, id).rendererCrashes == 1)
        }
    }

    /// Vulkan's renderer is a process of its own: the machine goes on without it, and may end well.
    @Test func aMachineThatEndsWellAfterTwoCrashesIsToldOf() throws {
        try withFolder { folder in
            let (library, id) = try machine(in: folder) { $0.vulkan = true }
            try run(library, id, printing: line, status: 0)
            #expect(library.problem == nil)
            try run(library, id, printing: line, status: 0)
            #expect(library.problem == Library.without3D && !now(library, id).acceleration)
            #expect(library.problemTitle?.contains("3D acceleration is now off") == true)
        }
    }

    @Test func aSavedStateKeepsThe3DItWasMadeWith() throws {
        try withFolder { folder in
            let (library, id) = try machine(in: folder)
            let state = Library.savedState(of: now(library, id).disk)
            try Data("state".utf8).write(to: URL(fileURLWithPath: state))
            for _ in 0..<3 {
                try run(library, id, printing: line, status: 11)
                #expect(library.problem?.contains("Discard Saved State") == true)
            }
            #expect(now(library, id).acceleration)
            try FileManager.default.removeItem(atPath: state)
            try run(library, id, printing: line, status: 11)
            #expect(!now(library, id).acceleration)
        }
    }

    /// A Vulkan machine goes on after the crash, and may print far more than the console keeps.
    @Test func aCrashFollowedByMuchMoreIsStillCounted() throws {
        try withFolder { folder in
            let (library, id) = try machine(in: folder) { $0.vulkan = true }
            let more = String(repeating: "[    9.9] a line of the system\n", count: 2000)
            try run(library, id, printing: line + more, status: 0)
            #expect(library.consoles[id]?.contains("renderer crashed") == false)
            #expect(now(library, id).rendererCrashes == 1)
        }
    }

    @Test func onlyTheWholeLineCounts() throws {
        try withFolder { folder in
            let log = folder.appendingPathComponent("log")
            func crashed(_ text: String) throws -> Bool {
                try Data(text.utf8).write(to: log)
                return Library.rendererCrashed(inLog: log)
            }
            let notice = "[notvm] the 3D renderer crashed"
            #expect(try crashed(line))
            #expect(try crashed(notice))
            #expect(try !crashed("echo \(notice)\n"))
            #expect(try !crashed("\(notice), it says\n"))
            #expect(try !crashed(""))
            // Cut in two by the pieces the log is read in.
            #expect(try crashed(String(repeating: "x", count: (1 << 20) - 10) + "\n\(notice)\nmore\n"))
            let link = folder.appendingPathComponent("link")
            try FileManager.default.createSymbolicLink(at: link, withDestinationURL: log)
            #expect(!Library.rendererCrashed(inLog: link))
        }
    }
}
