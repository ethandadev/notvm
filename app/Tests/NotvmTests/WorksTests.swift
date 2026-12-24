import Foundation
import Testing

@testable import Notvm

/// What says it works, works.

@Test func typingIntoAMachineThatHasDiedIsAnErrorAndNoSignal() throws {
    let input = Library.machineInput()
    #expect(fcntl(input.fileHandleForWriting.fileDescriptor, F_GETNOSIGPIPE) == 1)
    try input.fileHandleForReading.close()
    // Without the flag this write raises SIGPIPE, which ends the whole test run.
    #expect(throws: (any Error).self) { try input.fileHandleForWriting.write(contentsOf: Data("root\r".utf8)) }
}

/// A library of its own in a temporary folder, with one machine whose disk is there, that asks no machine how it is
/// and runs a program that always fails in the place of notvm.
@MainActor private func library(in folder: URL) throws -> (Library, Machine) {
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    setenv("NOTVM_LIBRARY", folder.appendingPathComponent("lib").path, 1)
    let library = Library()
    library.binaryOverride = URL(fileURLWithPath: "/usr/bin/false")
    let disk = folder.appendingPathComponent("a.img")
    try Data(repeating: 0, count: 512).write(to: disk)
    let id = try #require(library.add(disk: disk))
    return (library, try #require(library.machines.first { $0.id == id }))
}

private func temporaryFolder() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
}

@MainActor @Test func aShortcutThatCannotStartOrSnapshotFailsAndSaysWhy() async throws {
    let folder = temporaryFolder()
    defer { try? FileManager.default.removeItem(at: folder) }
    let (library, machine) = try library(in: folder)

    await #expect(throws: NotvmIntentError.self) { try await IntentLibrary.snapshot(of: machine, in: library) }
    try FileManager.default.removeItem(atPath: machine.disk)
    let error = #expect(throws: NotvmIntentError.self) { try IntentLibrary.start(machine, in: library) }
    guard case .failed(let why) = try #require(error) else {
        Issue.record("Not the app's words: \(String(describing: error))")
        return
    }
    #expect(why.contains("disk file is missing"))
    // The same words a second time are still this call's, and not taken for a disk that is busy.
    let again = #expect(throws: NotvmIntentError.self) { try IntentLibrary.start(machine, in: library) }
    guard case .failed = try #require(again) else {
        Issue.record("Not the app's words the second time: \(String(describing: again))")
        return
    }
}

@MainActor @Test func aSuspendedMachineIsNotAnnouncedAsStopped() throws {
    let folder = temporaryFolder()
    defer { try? FileManager.default.removeItem(at: folder) }
    let (library, machine) = try library(in: folder)
    var said: [String] = []
    library.notify = { said.append($1); _ = ($0, $2) }
    library.appIsInFront = { false }
    let status = try #require(Control.Status("running 12345 \(machine.disk)"))
    // Gone only after two answers are missed.
    func runAndLeave() {
        library.apply([machine.id: status])
        library.apply([:])
        library.apply([:])
        library.apply([:])
    }

    try Data("saved".utf8).write(to: URL(fileURLWithPath: Library.savedState(of: machine.disk)))
    runAndLeave()
    #expect(!library.running.contains(machine.id))
    #expect(said.isEmpty)

    try FileManager.default.removeItem(atPath: Library.savedState(of: machine.disk))
    runAndLeave()
    #expect(said == ["The machine has stopped."])
}

@Test func aTagFindsTheSameMachinesInTheSidebarTheOverviewAndThePalette() {
    var tagged = Machine(name: "Build box", system: .linux, disk: "a.img")
    tagged.tags = ["Work", "arm"]
    let plain = Machine(name: "Games", system: .windows, disk: "b.img")
    let machines = [tagged, plain]
    let titles = machines.map { "Start \($0.name)" }

    let sidebar = LibraryFilter.filter(machines, query: "work") { _ in .off }
    let overview = OverviewOrder.filter(machines, query: "work") { _ in .off }
    let palette = PaletteSearch.matches("work", in: titles, tags: machines.map { $0.tags ?? [] }).map { machines[$0] }
    #expect(sidebar.map(\.name) == ["Build box"])
    #expect(overview == sidebar)
    #expect(palette == sidebar)
    // A verb and a tag together, and nothing for a machine without it.
    #expect(PaletteSearch.matches("start wor", in: titles, tags: machines.map { $0.tags ?? [] }) == [0])
    #expect(PaletteSearch.matches("work", in: titles).isEmpty)
}
