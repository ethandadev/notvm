import Foundation
import Testing

@testable import Notvm

private func at(_ places: [SnapshotTree.Place]) -> [String] { places.map { "\($0.name) \($0.column),\($0.row)" } }

@Test func aLineOfSnapshotsIsStraightAndABranchHasARowOfItsOwn() {
    let places = SnapshotTree.places(["a", "b", "c", "d", "e"], parents: ["b": "a", "c": "b", "d": "a"])
    #expect(at(places) == ["a 0,0", "b 1,0", "c 2,0", "d 1,1", "e 0,2"])
}

@Test func parentsThatAreGoneOrGoInACircleLoseNoSnapshot() {
    let places = SnapshotTree.places(["a", "b", "c"], parents: ["a": "gone", "b": "c", "c": "b"])
    #expect(at(places) == ["a 0,0", "b 0,1", "c 1,1"])
}

@Test func theTreeIsReadFromWhatTheCommandLineKeeps() throws {
    let disk = FileManager.default.temporaryDirectory.appendingPathComponent("tree-\(UUID().uuidString)").path
    let folder = URL(fileURLWithPath: disk + ".snapshots")
    defer { try? FileManager.default.removeItem(at: folder) }
    try FileManager.default.createDirectory(at: folder.appendingPathComponent(".state"), withIntermediateDirectories: true)
    try Data("a".utf8).write(to: folder.appendingPathComponent(".state/b.parent"))
    try Data("b".utf8).write(to: folder.appendingPathComponent(".current"))
    #expect(SnapshotTree.parents(disk: disk, names: ["a", "b"]) == ["b": "a"])
    #expect(SnapshotTree.current(disk: disk, names: ["a", "b"]) == "b")
    // A parent that is gone is none, and one written in another case is the one listed.
    #expect(SnapshotTree.parents(disk: disk, names: ["b"]).isEmpty)
    #expect(SnapshotTree.parents(disk: disk, names: ["A", "b"]) == ["b": "A"])
    #expect(SnapshotTree.current(disk: disk, names: ["a", "B"]) == "B")
}

@Test func renameAndNoteAreOfferedOnlyByACommandLineThatKnowsThem() {
    #expect(SnapshotEdits(usage: "usage: notvm snapshot <disk> save|delete <name>").isEmpty)
    let usage = "notvm snapshot <disk> rename <old name> <new name>\n notvm snapshot <disk> note <name> <text>"
    #expect(SnapshotEdits(usage: usage) == [.rename, .note])
}

@Test func whatIsTypedIsMadeFitForTheCommandLine() {
    #expect(SnapshotEdits.name(" before the update ") == "before-the-update")
    #expect(SnapshotEdits.note(" one\ttwo\nthree ") == "one two three")
}
