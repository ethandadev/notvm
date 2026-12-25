import Foundation
import Testing

@testable import Notvm

@MainActor private func library(with names: [String], in folder: URL) throws -> (Library, [UUID]) {
    setenv("NOTVM_LIBRARY", folder.appendingPathComponent("lib").path, 1)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    let library = Library()
    let ids = try names.map { name -> UUID in
        let file = folder.appendingPathComponent("\(name).img")
        try Data().write(to: file)
        return try #require(library.add(disk: file))
    }
    return (library, ids)
}

@MainActor @Test func pinningIsKeptAndTakenOffAgain() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    let (library, ids) = try library(with: ["a", "b"], in: folder)
    library.setPinned(ids[1], true)
    #expect(library.pinnedMachines.map(\.name) == ["b"])
    #expect(library.unpinnedMachines.map(\.name) == ["a"])
    library.togglePinned(ids[1])
    #expect(library.pinnedMachines.isEmpty)
    #expect(library.machines.allSatisfy { $0.pinned == nil })
}

@MainActor @Test func draggingUnpinnedMachinesLeavesThePinnedOnesBe() throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    let (library, ids) = try library(with: ["a", "b", "c", "d"], in: folder)
    library.setPinned(ids[1], true)
    // Unpinned: a, c, d. Move d to the front of that list.
    library.moveUnpinned(IndexSet(integer: 2), to: 0)
    #expect(library.unpinnedMachines.map(\.name) == ["d", "a", "c"])
    #expect(library.pinnedMachines.map(\.name) == ["b"])
    // And a to the end.
    library.moveUnpinned(IndexSet(integer: 1), to: 3)
    #expect(library.unpinnedMachines.map(\.name) == ["d", "c", "a"])
}

@MainActor @Test func moveUpAndDownStopAtTheEndsOfTheUnpinnedList() throws {
    let keep = try Keep("move")
    var machines = ["a", "b", "c", "d"].map { Machine(name: $0, system: .linux, disk: "\($0).img") }
    machines[1].pinned = true
    for machine in machines { try keep.add(machine) }
    let library = keep.library
    let (a, b, c, d) = (machines[0].id, machines[1].id, machines[2].id, machines[3].id)

    #expect(!library.canMove(a, by: -1) && library.canMove(a, by: 1))
    #expect(library.canMove(d, by: -1) && !library.canMove(d, by: 1))
    // A pinned one is listed apart, and is not moved.
    #expect(!library.canMove(b, by: -1) && !library.canMove(b, by: 1))

    library.move(a, by: 1)
    #expect(library.unpinnedMachines.map(\.id) == [c, a, d])
    library.move(d, by: -1)
    #expect(library.unpinnedMachines.map(\.id) == [c, d, a])
    library.move(c, by: -1)
    #expect(library.unpinnedMachines.map(\.id) == [c, d, a])
    #expect(library.machines.contains { $0.id == b })
}
